use std::collections::{BTreeMap, BTreeSet};

use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, money as reads};
use centraid_domain::money::{self as fmt_money, CURRENCIES as CURRENCY_CODES, currency_name};
use centraid_domain::read::{Args, Read};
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
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, fill, home as home_words, money as words, shared};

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
pub const IMPORT_CSV: &str = "money/import-csv";
pub const ACCOUNTS: &str = "money/accounts";
const ADDED_ACCOUNT: &str = "new";
pub const NEW_ACCOUNT: &str = "money/account/new";
pub const BUDGETS: &str = "money/budgets";
pub const RULES: &str = "money/rules";
pub const CATEGORIES: &str = "money/categories";
const NEW_RULE: &str = "money/rules/new";
const NEW_CATEGORY: &str = "money/categories/new";
pub const CATEGORIES_RULES: &str = "money/categories-rules";
pub const IMPORT_EXPORT: &str = "money/import-export";
pub const TRASH: &str = "money/trash";
const TARGET: &str = "money/target";
const CATEGORIZE: &str = "money/categorize/";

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
        .exact(IMPORT_CSV, || Box::new(CsvImportRoom::default()))
        .exact(ACCOUNTS, || Box::new(AccountsRoom))
        .exact(NEW_ACCOUNT, || Box::new(AccountForm::default()))
        .exact(BUDGETS, || Box::new(BudgetsRoom::default()))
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
        .exact(IMPORT_EXPORT, || Box::new(ImportExportRoom))
        .exact(TRASH, || Box::new(MoneyTrash::default()))
        .exact("money/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some((category, month)) = key
                .strip_prefix("money/target/")
                .and_then(|rest| rest.split_once('/'))
                && let Some((month, currency)) = month.split_once('/')
                && let Some((y, m)) = month.split_once('-')
                && let (Ok(year), Ok(month)) = (y.parse::<i32>(), m.parse::<u32>())
                && (1..=12).contains(&month)
            {
                return Some(Box::new(TargetSheet::new(
                    category,
                    (year, month),
                    currency,
                )));
            }
            if let Some(ids) = key.strip_prefix(CATEGORIZE) {
                return super::organize::parse_ids(ids)
                    .map(|ids| Box::new(TxnCategorySheet { ids }) as Box<dyn RoomScreen>);
            }
            if let Some(id) = key.strip_prefix("money/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("money/txn/") {
                if let Some(page) = super::versions::resolve("money/txn", rest, &words::title(EN)) {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(TxnForm::edit_txn(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/transfer") {
                    return Some(Box::new(TransferSheet { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/category") {
                    return Some(Box::new(TxnCategorySheet {
                        ids: vec![id.to_owned()],
                    }));
                }
                return Some(Box::new(TxnDetailRoom {
                    id: rest.to_owned(),
                    not_them: BTreeSet::new(),
                }));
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
                if let Some(id) = rest.strip_suffix("/checkpoint") {
                    return Some(Box::new(CheckpointForm::new(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashAccountConfirm { id: id.to_owned() }));
                }
                return Some(Box::new(AccountDetailRoom {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("money/category/") {
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(CategoryEditForm::new(id.to_owned())));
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
    draft_key_for(door, "txn")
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
) -> blocks::Row {
    let day = crate::kit::civil::day_month(EN, &txn.posted_on);
    let meta = format!("{day} · {}", txn_words(txn));
    txn_look(sel, key, txn, tap).meta(&meta)
}

/// What a payment's row says, without its menu and swipe.
pub(super) fn txn_look(
    sel: &mut Sel,
    key: &str,
    txn: &reads::TxnSummary,
    tap: Handler,
) -> blocks::Row {
    let amount = if txn.transfer {
        fmt_minor(txn.amount_minor.saturating_abs(), &txn.currency)
    } else if txn.amount_minor > 0 {
        fmt_minor_signed(txn.amount_minor, &txn.currency)
    } else {
        fmt_minor(txn.amount_minor, &txn.currency)
    };
    let tone = if txn.amount_minor > 0 && !txn.transfer {
        wire::RoomTone::Net
    } else {
        wire::RoomTone::Neutral
    };
    let mark = if txn.transfer {
        blocks::tinted_glyph_mark("Transfer", "app.money")
    } else if let Some(category) = txn.category_id.as_deref() {
        blocks::tinted_glyph_mark(category_icon(category), category_hue(category))
    } else {
        blocks::initials_mark(&merchant_initial(&txn.title), "", true)
    };
    let mut row = blocks::row(sel, key, &txn.title, tap)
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
fn month_choice(sel: &mut Sel, (year, month): (i32, u32), now_ms: i64) -> wire::RoomBlock {
    let (cy, cm) = current_ym(now_ms);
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

/// `November 2026`.
fn month_title(year: i32, month: u32) -> String {
    format!("{} {year}", crate::kit::civil::month_name(EN, month))
}

#[derive(Default)]
struct MonthTotal {
    inflow: i64,
    outflow: i64,
    planned: i64,
}

/// The month's overview card (PartFigure month) and the Need-a-category line: for the currency used
/// most, spent with the plan bar and the pace tick (this month only), planned and left, days left,
/// and In, Out and Net; then a line for each other currency. Nothing is added across currencies.
fn month_overview(
    b: &mut Build<'_>,
    (year, month): (i32, u32),
    from_day: &str,
    to_day: &str,
    now_ms: i64,
) -> Vec<wire::RoomBlock> {
    let Ok(order) = currencies(b) else {
        return Vec::new();
    };
    let window = Args::new()
        .text("from_day", from_day)
        .text("to_day", to_day);
    let Ok(flows) = read_all_currency_pages(b, &reads::CASHFLOW_WINDOW, window) else {
        return Vec::new();
    };
    let mut totals: BTreeMap<String, MonthTotal> = BTreeMap::new();
    for flow in flows {
        let total = totals.entry(flow.currency).or_default();
        total.inflow = flow.inflow_minor;
        total.outflow = flow.outflow_minor;
    }
    if let Ok(budgets) = b.run(
        &reads::BUDGETS_FOR_MONTH,
        &Args::new().text("month", ym_string(year, month)),
    ) {
        for budget in budgets.rows {
            let total = totals.entry(budget.currency).or_default();
            total.planned = total.planned.saturating_add(budget.amount_minor);
        }
    }
    let mut totals = by_use(totals, &order);
    let (currency, total) = totals.remove(0);
    let MonthTotal {
        inflow,
        outflow,
        planned,
    } = total;
    let (cy, cm) = current_ym(now_ms);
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
        let spent_bp = outflow.saturating_mul(10_000) / planned;
        figure.plan_bp = Some(u32::try_from(spent_bp.clamp(0, 10_000)).unwrap_or(10_000));
        if this_month {
            figure.pace_bp = Some(day_of_month * 10_000 / days_in_month.max(1));
        }
        figure.caption = planned_words(planned, outflow, &currency);
    }
    if this_month {
        figure.trailing =
            words::days_left(EN, u64::from(days_in_month.saturating_sub(day_of_month)));
    }
    let net = inflow.saturating_sub(outflow);
    figure.columns = vec![
        wire::RoomFigureColumn {
            label: words::overview_in(EN),
            value: fmt_minor(inflow, &currency),
            tone: wire::RoomTone::Neutral as i32,
        },
        wire::RoomFigureColumn {
            label: words::overview_out(EN),
            value: fmt_minor(outflow, &currency),
            tone: wire::RoomTone::Neutral as i32,
        },
        wire::RoomFigureColumn {
            label: words::overview_net(EN),
            value: fmt_minor_signed(net, &currency),
            tone: if net > 0 {
                wire::RoomTone::Net
            } else {
                wire::RoomTone::Neutral
            } as i32,
        },
    ];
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
                    planned_words(total.planned, total.outflow, code)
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
    let note = small_note(&words::pending_total_policy(EN));
    let note_first = b.door.platform() == "ios";
    if note_first {
        out.push(note.clone());
    }

    if let Some(count) = super::money_metrics::review_count(b).filter(|count| *count > 0) {
        out.push(
            blocks::row(
                &mut b.sel,
                "review-banner",
                &fill(&words::review_banner(EN), &[("n", &count.to_string())]),
                Handler::Open(super::money_metrics::REVIEW.to_owned()),
            )
            .mark(blocks::initials_mark(
                &count.to_string(),
                "state.amber",
                true,
            ))
            .trailing(&words::review_banner_key(EN), wire::RoomTone::Warning)
            .boxed("amber")
            .into_block(),
        );
    }
    if !note_first {
        out.push(note);
    }
    out
}

fn planned_words(planned: i64, outflow: i64, currency: &str) -> String {
    let left = planned.saturating_sub(outflow);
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

/// `Wed 11 March` for a civil day, or the input when it is not one.
fn day_words(day: &str) -> String {
    crate::kit::civil::day_month(EN, day)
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

#[derive(Clone, Default)]
enum AmountEdit {
    #[default]
    Valid,
    Invalid(String),
    TooLarge,
}

impl AmountEdit {
    fn valid(&self) -> bool {
        matches!(self, Self::Valid)
    }

    fn read(&mut self, input: &Input, currency: &str) -> Option<i64> {
        let minor = entered_minor(input, currency);
        match (minor, input) {
            (Some(_), _) => *self = Self::Valid,
            (None, Input::Text(text)) => *self = Self::Invalid(text.clone()),
            _ => {}
        }
        minor
    }

    fn magnitude(&mut self, input: &Input, currency: &str) -> Option<i64> {
        let minor = self.read(input, currency)?.checked_abs();
        if minor.is_none() {
            *self = Self::TooLarge;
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
            Self::Invalid(text) => field
                .money_entry(text)
                .error(&words::field_amount_invalid(EN)),
            Self::TooLarge => field.error(&words::field_amount_too_large(EN)),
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
            "····{}",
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

fn current_ym(now_ms: i64) -> (i32, u32) {
    let (y, m, _) = crate::kit::civil::epoch_ms_to_ymd(now_ms);
    (y, m)
}

fn shift_ym(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let y = total.div_euclid(12);
    let m = total.rem_euclid(12) as u32 + 1;
    (y, m)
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
pub(super) fn month_spend(b: &mut Build<'_>, now_ms: i64) -> Result<Vec<String>, String> {
    let (y, m) = current_ym(now_ms);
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
        AccountType::Asset | AccountType::Loan => return None,
    })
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
            "more/import-export",
            &words::more_import_export(EN),
            &words::more_import_export_meta(EN),
            "Download",
            Handler::Open(IMPORT_EXPORT.to_owned()),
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

fn transfer_item(sel: &mut Sel, at: &str, id: &str, linked: bool) -> wire::RoomMenuItem {
    if linked {
        blocks::menu_item(
            sel,
            at,
            &words::menu_unlink_transfer(EN),
            Handler::Act(Act::new("txn.unlink_transfer", json!({ "id": id }))),
        )
    } else {
        blocks::menu_item(
            sel,
            at,
            &words::menu_link_transfer(EN),
            Handler::Open(format!("money/txn/{id}/transfer")),
        )
    }
}

fn txn_row_menu(sel: &mut Sel, txn: &reads::TxnSummary) -> wire::RoomMenu {
    let id = &txn.id;
    let starred = txn.starred_at.is_some();
    let star_act = if starred {
        Act::new(
            "flag.clear/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    } else {
        Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    };
    let mut trash = blocks::menu_item(
        sel,
        &format!("row/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash.destructive = true;
    let items = vec![
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/open"),
            &shared::kit_open(EN),
            Handler::Open(format!("money/txn/{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/edit"),
            &words::menu_edit(EN),
            Handler::Open(format!("money/txn/{id}/edit")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/star"),
            &if starred {
                words::menu_unstar(EN)
            } else {
                words::menu_star(EN)
            },
            Handler::Act(star_act),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/select"),
            &words::menu_select(EN),
            Handler::SelectWith(id.to_owned()),
        ),
        trash,
    ];
    let mut items = items;
    items.insert(
        items.len() - 1,
        transfer_item(sel, &format!("row/{id}/menu/transfer"), id, txn.transfer),
    );
    blocks::menu(
        &format!("row/{id}/menu"),
        vec![blocks::menu_section("", items)],
        sel,
    )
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

fn search_results(b: &mut Build<'_>, key: &str) -> Option<wire::Room> {
    search_view::page(
        b,
        key,
        search_view::Results {
            title: &words::title(EN),
            placeholder: &words::search_placeholder(EN),
            kinds: &["txn", "account"],
            mark: glyph("Coin", "app.money"),
            nothing: &words::empty_search_title(EN),
            no_match: &words::empty_search_body(EN),
        },
        |b, key| money_band(&mut b.sel, key),
        |b, _| search_view::rows(b, false),
    )
}

impl RoomScreen for ActivityRoom {
    fn key(&self) -> String {
        MONEY.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, MONEY) {
            return found;
        }
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, MONEY)
                    .title(&words::title(EN))
                    .band(money_band(&mut b.sel, MONEY))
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
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let uncategorized_only = b.ui.is_filtered(FILTER_UNCATEGORIZED);
        let pending_only = b.ui.is_filtered(FILTER_PENDING);
        let transfers_only = b.ui.is_filtered(FILTER_TRANSFERS);
        let now_ms = b.door.now_ms();
        let (year, month) = *self.year_month.get_or_insert_with(|| current_ym(now_ms));
        let (from_day, to_day) = month_bounds(year, month);
        let query_args = Args::new()
            .day("from_day", &from_day)
            .day("to_day", &to_day)
            .text("account_id", self.account_filter.as_deref().unwrap_or(""))
            .text("category_id", self.category_filter.as_deref().unwrap_or(""))
            .int("pending_only", if pending_only { 1 } else { 0 })
            .int("uncategorized_only", if uncategorized_only { 1 } else { 0 })
            .int("transfers_only", if transfers_only { 1 } else { 0 });
        let activity = if self
            .account_filter
            .as_deref()
            .is_some_and(|id| !id.is_empty())
        {
            &reads::ACCOUNT_ACTIVITY_FILTERED
        } else {
            &reads::TXN_ACTIVITY_FILTERED
        };
        let answer = b.reload(activity, &query_args, self.page_size());

        let answer = match answer {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, MONEY)
                    .title(&words::title(EN))
                    .band(money_band(&mut b.sel, MONEY))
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
        b.ui.list(all_ids);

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

        let mut category_items = vec![{
            let mut item = blocks::menu_item(
                &mut b.sel,
                "filter/category/all",
                &words::filter_all_categories(EN),
                Handler::Tag("filter:category:all".to_owned()),
            );
            item.checked = self.category_filter.is_none();
            item
        }];
        for cat in &categories {
            let mut item = blocks::menu_item(
                &mut b.sel,
                &format!("filter/category/{}", cat.id),
                &cat.title,
                Handler::Tag(format!("filter:category:{}", cat.id)),
            );
            item.checked = self.category_filter.as_deref() == Some(cat.id.as_str());
            category_items.push(item);
        }

        let mut uncat_item = blocks::menu_item(
            &mut b.sel,
            FILTER_UNCATEGORIZED,
            &words::filter_uncategorized(EN),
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

        let filter_menu = blocks::menu(
            "money/filter",
            vec![
                blocks::menu_section(
                    &words::filter_section_show(EN),
                    vec![uncat_item, pending_item, transfers_item],
                ),
                blocks::menu_section(&words::filter_section_account(EN), account_items),
                blocks::menu_section(&words::filter_section_category(EN), category_items),
            ],
            &mut b.sel,
        );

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

        let (filter_menu, filters) = super::frame::split_filters(filter_menu, usize::MAX);
        let mut frame = room(wire::RoomKind::AppPlace, MONEY)
            .title(&words::title(EN))
            .filter_select(&mut b.sel, filter_menu, filters, b.ui)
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
            let mut categorize = blocks::menu_item(
                &mut b.sel,
                "selection/categorize",
                &words::menu_categorize(EN),
                Handler::Tag("bulk:categorize".to_owned()),
            );
            categorize.enabled = !picked.is_empty();
            let mut actions = vec![categorize];
            if !picked.is_empty() {
                actions.push(blocks::menu_item(
                    &mut b.sel,
                    "selection/organize",
                    &shared::organize(EN),
                    Handler::Open(super::organize::route(&picked)),
                ));
                actions.extend(super::organize::move_item(
                    &mut b.sel,
                    "selection/move",
                    "txn",
                    &picked,
                ));
            }
            let mut trash_item = blocks::menu_item(
                &mut b.sel,
                "selection/trash",
                &shared::trash_move(EN),
                Handler::Tag("bulk:trash".to_owned()),
            );
            trash_item.destructive = true;
            trash_item.enabled = !picked.is_empty();
            actions.push(trash_item);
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
                    "",
                    Some(clear),
                )]
            } else if first::holds(b, "txn") {
                vec![blocks::empty(
                    glyph("Coin", "app.money"),
                    &fill(
                        &words::empty_month(EN),
                        &[("month", &crate::kit::civil::month_name(EN, month))],
                    ),
                    "",
                    None,
                )]
            } else {
                vec![first::first_open(
                    b,
                    first::FirstOpen {
                        app: "money",
                        icon: "Coin",
                        hue: "app.money",
                        sentence: home_words::first_open_money(EN),
                        action: Some((
                            Handler::Open(IMPORT_CSV.to_owned()),
                            words::empty_action(EN),
                        )),
                        tail: first::Tail::None,
                        refused: None,
                    },
                )]
            }
        } else {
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
                let mut section = blocks::section(
                    &mut b.sel,
                    &format!("section/activity/{day}"),
                    &crate::kit::civil::relative_day(EN, &day, &today),
                )
                .style(wire::RoomSectionStyle::Day)
                .tone(wire::RoomTone::Accent)
                .count_label(&total)
                .blocks(rows);
                if index == last && answer.next.is_some() {
                    section = section.next_page(&mut b.sel, "section/activity/next");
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
        if !selecting && (!filtered.is_empty() || first::holds(b, "txn")) {
            let mut head = vec![month_choice(&mut b.sel, (year, month), now_ms)];
            if !has_filters {
                head.extend(month_overview(b, (year, month), &from_day, &to_day, now_ms));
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
    fn ym(&mut self, now_ms: i64) -> (i32, u32) {
        *self.year_month.get_or_insert_with(|| current_ym(now_ms))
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
        let now_ms = b.door.now_ms();
        let (year, month) = self.ym(now_ms);
        let (from_day, to_day) = month_bounds(year, month);
        let failed = |b: &mut Build<'_>, reason: &str| {
            room(wire::RoomKind::AppPlace, SPENDING)
                .title(&words::spending_title(EN))
                .band(money_band(&mut b.sel, SPENDING))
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
        let budgets = match b.run(
            &reads::BUDGETS_FOR_MONTH,
            &Args::new().text("month", ym_string(year, month)),
        ) {
            Ok(answer) => answer.rows,
            Err(refused) => return failed(b, &refused.0),
        };

        #[derive(Default)]
        struct CurrencySpend {
            spent: i64,
            budget: i64,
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

        let mut blocks_out = vec![month_choice(&mut b.sel, (year, month), now_ms)];
        for (code, mut group) in by_use(groups, &order) {
            let value = fmt_minor(group.spent, &code);
            let mut figure = wire::RoomFigure {
                value: value.clone(),
                ..Default::default()
            };
            if group.budget > 0 {
                let of = fill(
                    &words::spending_of_budget(EN),
                    &[("amount", &fmt_minor(group.budget, &code))],
                );
                figure.value = format!("{value} {of}");
                figure.value_parts = vec![
                    blocks::figure_part(&value, false),
                    blocks::figure_part(&of, true),
                ];
                if group.spent > group.budget {
                    figure.tone = wire::RoomTone::Warning as i32;
                }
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
                    Handler::Open(format!("{TARGET}/{id}/{}/{code}", ym_string(year, month))),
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
            let caption = if group.budget > 0 {
                words::spending_spent_budget(EN)
            } else {
                String::new()
            };
            blocks_out.push(
                blocks::section(&mut b.sel, &format!("section/currency/{code}"), &code)
                    .style(wire::RoomSectionStyle::Card)
                    .count_label(&caption)
                    .blocks(rows)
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
                .int("transfers_only", 0),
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

/// What one category's month looks like to its target sheet, all in the vault's currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TargetMonth {
    /// The month's target and whether its unused money carries, if it has one.
    budget: Option<(i64, bool)>,
    spent: i64,
}

/// What carries into the month after `months` (oldest first): each month that carries passes on
/// what is left of its target and of what it was handed; a month that does not carries nothing.
fn carried_into(months: &[TargetMonth]) -> i64 {
    months
        .iter()
        .fold(0_i64, |carried, month| match month.budget {
            Some((amount, true)) => amount
                .saturating_add(carried)
                .saturating_sub(month.spent)
                .max(0),
            _ => 0,
        })
}

/// How many earlier months the target sheet averages and walks for carried money.
const TARGET_HISTORY: i32 = 6;

struct TargetSheet {
    edit: AmountEdit,
    category_id: String,
    ym: (i32, u32),
    amount: Option<i64>,
    currency: String,
    carry: Option<bool>,
    average: i64,
    had_target: bool,
}

impl TargetSheet {
    fn new(category_id: &str, ym: (i32, u32), currency: &str) -> Self {
        Self {
            edit: AmountEdit::default(),
            category_id: category_id.to_owned(),
            ym,
            amount: None,
            currency: currency.to_owned(),
            carry: None,
            average: 0,
            had_target: false,
        }
    }

    fn failed(&self, b: &mut Build<'_>, reason: &str) -> wire::Room {
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::target_sheet_title(EN))
            .failed(&mut b.sel, reason, &shared::kit_retry(EN))
            .build()
    }

    fn month_of(
        b: &mut Build<'_>,
        category_id: &str,
        currency: &str,
        (year, month): (i32, u32),
    ) -> Result<TargetMonth, super::door::Refused> {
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
                &reads::BUDGETS_FOR_MONTH,
                &Args::new().text("month", ym_string(year, month)),
            )?
            .rows
            .into_iter()
            .find(|row| row.category_id == category_id && row.currency == currency)
            .map(|row| (row.amount_minor, row.carry));
        Ok(TargetMonth { budget, spent })
    }
}

impl RoomScreen for TargetSheet {
    fn key(&self) -> String {
        format!(
            "{TARGET}/{}/{}/{}",
            self.category_id,
            ym_string(self.ym.0, self.ym.1),
            self.currency
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let currency = self.currency.clone();
        let category = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows.into_iter().find(|row| row.id == self.category_id),
            Err(refused) => return self.failed(b, &refused.0),
        };
        let Some(category) = category else {
            return self.failed(b, &shared::read_failed(EN));
        };
        let mut history = Vec::new();
        for back in (1..=TARGET_HISTORY).rev() {
            let (y, m) = shift_ym(self.ym.0, self.ym.1, -back);
            match Self::month_of(b, &self.category_id, &currency, (y, m)) {
                Ok(month) => history.push(month),
                Err(refused) => return self.failed(b, &refused.0),
            }
        }
        let this = match Self::month_of(b, &self.category_id, &currency, self.ym) {
            Ok(month) => month,
            Err(refused) => return self.failed(b, &refused.0),
        };
        let unit = 10_i64.pow(u32::from(fmt_money::minor_units(&currency)));
        let total = history
            .iter()
            .fold(0_i64, |sum, month| sum.saturating_add(month.spent));
        self.average = (total / i64::from(TARGET_HISTORY)).saturating_add(unit / 2) / unit * unit;
        self.had_target = this.budget.is_some();
        let amount = *self
            .amount
            .get_or_insert(this.budget.map_or(self.average, |(amount, _)| amount));
        let carry = *self
            .carry
            .get_or_insert(this.budget.is_some_and(|(_, carry)| carry));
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
        let (next_y, next_m) = shift_ym(self.ym.0, self.ym.1, 1);

        let facts = blocks::figure_block(wire::RoomFigure {
            columns: vec![
                wire::RoomFigureColumn {
                    label: words::target_average(EN),
                    value: fmt_minor(self.average, &currency),
                    tone: wire::RoomTone::Neutral as i32,
                },
                wire::RoomFigureColumn {
                    label: words::target_spent(EN),
                    value: fmt_minor(this.spent, &currency),
                    tone: wire::RoomTone::Neutral as i32,
                },
                wire::RoomFigureColumn {
                    label: words::target_carried(EN),
                    value: fmt_minor(carried_in, &currency),
                    tone: wire::RoomTone::Neutral as i32,
                },
            ],
            ..Default::default()
        });
        let amount_field = self
            .edit
            .field(
                &mut b.sel,
                "amount",
                &words::target_each_month(EN),
                amount,
                &currency,
                &fmt_minor(amount, &currency),
            )
            .accessory(blocks::action(
                &mut b.sel,
                "target/average",
                &words::target_use_average(EN),
                "",
                Handler::Tag("target:average".to_owned()),
            ));
        let carry_field = form::toggle(&mut b.sel, "carry", &words::target_carry(EN), carry)
            .hint(&words::target_carry_hint(EN));
        let prefill = this.budget.unwrap_or((self.average, false));
        let save = Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::target_save(EN),
                save: Handler::Tag("target:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.edit.valid() && this.budget != Some((amount, carry)),
                dirty: (amount, carry) != prefill,
                drafted: false,
            },
        ));
        let amount_form = form::form(vec![amount_field.build()], Vec::new(), save);
        let carry_form = form::form(vec![carry_field.build()], Vec::new(), Save::None);
        let preview = blocks::still_row(
            &mut b.sel,
            "target/next",
            &fill(
                &words::target_next(EN),
                &[("month", &month_title(next_y, next_m))],
            ),
        )
        .meta(&if carry {
            words::target_next_carries(EN)
        } else {
            words::target_next_plain(EN)
        })
        .amount(&fmt_minor(next, &currency), wire::RoomTone::Neutral)
        .boxed("neutral")
        .into_block();
        let heading = blocks::hero(&fill(
            &words::target_title(EN),
            &[("category", &category.title)],
        ))
        .line(&month_title(self.ym.0, self.ym.1))
        .leading()
        .block();
        let mut content = vec![heading, facts, amount_form, carry_form, preview];
        if self.had_target {
            let mut remove = blocks::destructive(
                &mut b.sel,
                "target/remove",
                &words::target_remove(EN),
                "",
                Handler::Tag("target:remove".to_owned()),
            );
            remove.link = true;
            content.push(blocks::action_stack(vec![remove]));
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::target_sheet_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let month = ym_string(self.ym.0, self.ym.1);
        let (amount, sentence) = match tag {
            "amount" => {
                if let Some(minor) = self.edit.read(input, &self.currency) {
                    self.amount = Some(minor.max(0));
                }
                return Outcome::default();
            }
            "carry" => {
                if let Input::Flag(on) = input {
                    self.carry = Some(*on);
                }
                return Outcome::default();
            }
            "target:average" => {
                self.edit = AmountEdit::Valid;
                self.amount = Some(self.average);
                return Outcome::default();
            }
            "cancel" => return Outcome::pop(),
            "target:save" if self.edit.valid() => {
                (json!(self.amount.unwrap_or(0)), words::target_saved(EN))
            }
            "target:remove" => (Value::Null, words::target_removed(EN)),
            _ => return Outcome::default(),
        };
        let mut input = json!({
            "month": month,
            "category_id": self.category_id,
            "currency": self.currency,
            "amount_minor": amount,
        });
        if !amount.is_null()
            && let Some(map) = input.as_object_mut()
        {
            map.insert("carry".to_owned(), json!(self.carry.unwrap_or(false)));
        }
        match e.door.act(&Act::new("budget.set", input)) {
            Ok(done) => {
                let mut outcome = Outcome::done(&sentence, done.undo);
                outcome.nav = super::screen::Nav::Pop;
                outcome
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[cfg(test)]
mod target_tests {
    use super::Input;
    use super::{TargetMonth, carried_into, entered_minor};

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
    fn carried_money_is_what_each_carrying_month_left() {
        let month = |budget, spent| TargetMonth { budget, spent };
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
        let now_ms = b.door.now_ms();
        let (end_y, end_m) = *self.year_month.get_or_insert_with(|| current_ym(now_ms));
        let account = self.account_filter.clone().unwrap_or_default();
        let failed = |b: &mut Build<'_>, reason: &str| {
            room(wire::RoomKind::AppPlace, CASHFLOW)
                .title(&words::cashflow_title(EN))
                .band(money_band(&mut b.sel, CASHFLOW))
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
        let mut blocks_out = vec![month_choice(&mut b.sel, (end_y, end_m), now_ms)];
        for (currency, flows) in by_use(by_currency, &order) {
            let mut inflow_points = Vec::new();
            let mut outflow_points = Vec::new();
            let mut any = false;
            let mut latest = (0_i64, 0_i64);
            for (index, label, key, _) in &months {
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
                summary: words::cashflow_chart_summary(EN),
                series,
                x_ticks: months
                    .iter()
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
                months
                    .iter()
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
            let Some(figure_net) = figure_inflow.checked_sub(figure_outflow) else {
                return failed(b, &shared::read_failed(EN));
            };
            let month = blocks::figure_block(wire::RoomFigure {
                label: figure_label,
                columns: vec![
                    wire::RoomFigureColumn {
                        label: words::overview_in(EN),
                        value: fmt_minor(figure_inflow, &currency),
                        tone: wire::RoomTone::Neutral as i32,
                    },
                    wire::RoomFigureColumn {
                        label: words::overview_out(EN),
                        value: fmt_minor(figure_outflow, &currency),
                        tone: wire::RoomTone::Neutral as i32,
                    },
                    wire::RoomFigureColumn {
                        label: words::overview_net(EN),
                        value: fmt_minor(figure_net, &currency),
                        tone: wire::RoomTone::Neutral as i32,
                    },
                ],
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
                    &[("amount", &fmt_minor(net, &currency))],
                ))
                .style(wire::RoomSectionStyle::Card)
                .blocks(vec![
                    small_note(&words::cashflow_chart_summary(EN)),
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
                match b.run($read, &$args) {
                    Ok(answer) => answer.rows,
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
        let txn = match b.run(&reads::TXN_BY_ID, &Args::new().text("id", &self.id)) {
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
                    "",
                    None,
                )])
                .build();
        };

        let splits = required_rows!(&reads::TXN_SPLITS, Args::new().text("txn", &self.id));
        let sources = required_rows!(&reads::TXN_SOURCES, Args::new().text("txn", &self.id));
        let transfers = required_rows!(&reads::TXN_TRANSFER, Args::new().text("txn", &self.id));
        let attached = required_rows!(&entity_reads::ATTACHMENTS, Args::new().text("id", &self.id));
        let rev_count = match b.run(&reads::REVISIONS_COUNT, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next().map_or(0, |count| count.0),
            Err(_) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::txn_detail_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };

        let amount_str = fmt_minor(txn.amount_minor, &txn.currency);
        let starred = txn.starred_at.is_some();
        let star_act = if starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        };
        let trash_act =
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back());
        let star_label = if starred {
            words::menu_unstar(EN)
        } else {
            words::menu_star(EN)
        };
        let mut menu_items = vec![
            blocks::iconed_item(
                blocks::menu_item(
                    &mut b.sel,
                    "menu/share",
                    &words::menu_share(EN),
                    Handler::Tag("share".to_owned()),
                ),
                "Share",
            ),
            blocks::iconed_item(
                blocks::menu_item(&mut b.sel, "menu/star", &star_label, Handler::Act(star_act)),
                "Star",
            ),
        ];
        menu_items.push(blocks::iconed_item(
            blocks::menu_item(
                &mut b.sel,
                "menu/tag",
                &words::menu_tag(EN),
                Handler::Open(super::organize::route(&[&self.id])),
            ),
            "Tag",
        ));
        menu_items.push(super::link_picker::menu_item(&mut b.sel, "menu", &self.id));
        menu_items.push(blocks::iconed_item(
            transfer_item(&mut b.sel, "menu/transfer", &self.id, !transfers.is_empty()),
            "Link",
        ));
        let mut trash_item = blocks::iconed_item(
            blocks::menu_item(&mut b.sel, "menu/trash", &shared::trash_move(EN), trash_act),
            "Trash",
        );
        trash_item.destructive = true;
        menu_items.push(trash_item);
        let page_menu = blocks::menu(
            "txn/menu",
            vec![blocks::menu_section("", menu_items)],
            &mut b.sel,
        );

        let mut direction = vec![if txn.amount_minor > 0 {
            words::money_in(EN)
        } else {
            words::money_out(EN)
        }];
        if txn.status == "pending" {
            direction.push(words::pending_chip(EN));
        }
        let direction = direction.join(" · ");
        let mut blocks_out = vec![blocks::figure_block(wire::RoomFigure {
            value: format!("{amount_str} {direction}"),
            value_parts: vec![
                blocks::figure_part(&amount_str, false),
                blocks::figure_part(&direction, true),
            ],
            mono: true,
            bare: true,
            chips: if splits.is_empty() {
                vec![blocks::chip(
                    &words::no_category_chip(EN),
                    wire::RoomTone::Warning,
                )]
            } else {
                Vec::new()
            },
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
                &crate::kit::civil::short_date(EN, &txn.posted_on),
                wire::RoomFactKind::Date,
            ),
        ];
        if let Some(bank) = sources.iter().find_map(|src| {
            serde_json::from_str::<Value>(&src.stated)
                .ok()
                .and_then(|stated| {
                    stated
                        .pointer("/line/description")
                        .and_then(Value::as_str)
                        .filter(|text| !text.trim().is_empty())
                        .map(str::to_owned)
                })
        }) {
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
        if let Some(memo) = txn.memo.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::field_memo(EN),
                memo,
                wire::RoomFactKind::Text,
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
                &crate::kit::civil::short_date(EN, value_date),
                wire::RoomFactKind::Date,
            ));
        }
        blocks_out.push(blocks::facts(facts));
        if splits.len() <= 1 {
            let category = splits.first().map_or_else(
                || words::field_none(EN),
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
                other_title,
                Handler::Open(format!("money/txn/{other_id}")),
            )
            .meta(&format!("{account} · {}", day_words(other_day)))
            .amount(&fmt_minor(other_minor, other_cur), wire::RoomTone::Neutral)
            .into_block();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/transfer", &words::section_transfer(EN))
                    .trailing(blocks::action(
                        &mut b.sel,
                        "transfer/unlink",
                        &words::menu_unlink_transfer(EN),
                        "Link",
                        Handler::Act(Act::new("txn.unlink_transfer", json!({ "id": self.id }))),
                    ))
                    .block(tr_row)
                    .into_block(),
            );
        }

        // Statement says (S3/N1): compare live values against source.stated
        if let Some(src) = sources.first() {
            let mut says_fields = Vec::new();
            if let Some(stated_title) = src.stated_title.as_deref().filter(|s| !s.is_empty())
                && stated_title != txn.title
            {
                says_fields.push(blocks::says_field(
                    &mut b.sel,
                    "says/title",
                    &words::field_title(EN),
                    stated_title,
                    &txn.title,
                    Handler::Tag(format!("take:title:{stated_title}")),
                ));
            }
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
                        Handler::Tag(format!("take:amount:{stated_minor}")),
                    ));
                }
                if let Some(stated_day) = stated_json.get("posted_on").and_then(Value::as_str)
                    && stated_day != txn.posted_on
                {
                    says_fields.push(blocks::says_field(
                        &mut b.sel,
                        "says/date",
                        &words::field_date(EN),
                        &day_words(stated_day),
                        &day_words(&txn.posted_on),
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
            .title(&txn.title)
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
        if let Some(outcome) = super::person_links::refuse_with(&mut self.not_them, tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if tag == "share" {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let detail = match reader.run(&reads::TXN_BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let Some(txn) = detail else {
                return Outcome::refuse(&words::txn_not_found(EN));
            };
            return super::export::share(
                &txn.title,
                "txn",
                txn.memo.as_deref(),
                &words::shared(EN),
            );
        }
        if let Some(title) = tag.strip_prefix("take:title:") {
            return match e.door.act(&Act::new(
                "entity.retitle",
                json!({ "id": self.id, "title": title }),
            )) {
                Ok(done) => Outcome::done(&words::statement_taken(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Some(amount_str) = tag.strip_prefix("take:amount:")
            && let Ok(minor) = amount_str.parse::<i64>()
        {
            return match e.door.act(&Act::new(
                "txn.edit",
                json!({ "id": self.id, "amount_minor": minor }),
            )) {
                Ok(done) => Outcome::done(&words::statement_taken(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Some(day) = tag.strip_prefix("take:date:") {
            return match e.door.act(&Act::new(
                "txn.edit",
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
                    "",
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
                    &side.title,
                    Handler::Tag(format!("link:{}", side.id)),
                )
                .meta(&format!(
                    "{} · {}",
                    side.account_title,
                    day_words(&side.posted_on)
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
            "txn.link_transfer",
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

struct TxnCategorySheet {
    ids: Vec<String>,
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
            b.run(&reads::TXN_SPLITS, &Args::new().text("txn", id))
                .map(|answer| (categories, Some(answer.rows)))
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
            blocks::section(&mut b.sel, "section/none", "")
                .block(
                    blocks::row(
                        &mut b.sel,
                        "pick/none",
                        &words::no_category_chip(EN),
                        Handler::Tag("pick:".to_owned()),
                    )
                    .selected(splits.as_ref().is_some_and(Vec::is_empty))
                    .into_block(),
                )
                .into_block(),
        ];
        for (index, (heading, members)) in category_groups(&categories).into_iter().enumerate() {
            let rows: Vec<wire::RoomBlock> = members
                .iter()
                .map(|c| {
                    blocks::row(
                        &mut b.sel,
                        &format!("pick/{}", c.id),
                        &c.title,
                        Handler::Tag(format!("pick:{}", c.id)),
                    )
                    .mark(blocks::tinted_glyph_mark(
                        category_icon(&c.id),
                        category_hue(&c.id),
                    ))
                    .selected(current == Some(c.id.as_str()))
                    .into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, &format!("section/group/{index}"), &heading)
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(rows)
                    .into_block(),
            );
        }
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
        match e.door.act(&Act::new(
            "txn.categorize",
            json!({ "ids": self.ids, "category_id": category }),
        )) {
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
                let sentence = match (category, title) {
                    (None, _) => words::category_removed(EN),
                    (Some(_), Some(title)) => {
                        fill(&words::filed_under(EN), &[("category", &title)])
                    }
                    (Some(_), None) => words::category_set(EN),
                };
                let mut outcome = Outcome::done(&sentence, done.undo);
                outcome.nav = super::screen::Nav::Pop;
                outcome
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
    account_id: String,
    status: String,
    splits: BTreeMap<usize, SplitDraft>,
    next_split: usize,
    splits_edited: bool,
    split_typed: bool,
    category_id: String,
    category_chosen: bool,
    more: bool,
    dirty: bool,
    drafted: bool,
    error: Option<String>,
    date_error: Option<String>,
    value_date_error: Option<String>,
}

impl TxnForm {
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
            account_id: String::new(),
            status: "posted".to_owned(),
            splits: BTreeMap::new(),
            next_split: 0,
            splits_edited: false,
            split_typed: false,
            category_id: String::new(),
            category_chosen: false,
            more: false,
            dirty: false,
            drafted: false,
            error: None,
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
                    "memo": s.memo,
                })
            })
            .collect();
        let mut map = Map::new();
        map.insert("amount_minor".to_owned(), json!(self.amount_minor));
        map.insert("is_income".to_owned(), json!(self.is_income));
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
            "kind": "txn",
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
        if let Some(minor) = fields.get("amount_minor").and_then(Value::as_i64) {
            self.amount_minor = minor;
        }
        if let Some(inc) = fields.get("is_income").and_then(Value::as_bool) {
            self.is_income = inc;
        }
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
                        edit: AmountEdit::default(),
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
            None => NEW_TXN.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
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
                let restored = self.restore_draft(b.door);
                if !restored {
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

        let title = if self.editing_id.is_some() {
            words::edit_txn_title(EN)
        } else {
            words::new_txn_title(EN)
        };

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
        let signed_minor = self.raw_amount_minor.unwrap_or_else(|| {
            if self.is_income {
                self.amount_minor
            } else {
                -self.amount_minor
            }
        });
        let display = if self.raw_amount_minor.is_some() {
            fmt_minor_signed(signed_minor, &currency)
        } else {
            fmt_minor(signed_minor, &currency)
        };

        self.currency.clone_from(&currency);
        let mut amount_field = self
            .edit
            .field(
                &mut b.sel,
                "amount",
                &words::field_amount(EN),
                self.raw_amount_minor.unwrap_or(self.amount_minor),
                &currency,
                &display,
            )
            .required();
        if self.editing_id.is_none() {
            amount_field = amount_field.focused();
        }
        if let Some(err) = &self.error {
            amount_field = amount_field.error(err);
        }

        let direction_field = form::choice(
            &mut b.sel,
            "direction",
            &words::field_direction(EN),
            wire::RoomChoiceStyle::Segmented,
            vec![
                blocks::option("expense", &words::direction_expense(EN), !self.is_income),
                blocks::option("income", &words::direction_income(EN), self.is_income),
            ],
        )
        .label_hidden();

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

        let title_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "title",
            &words::field_payee(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&words::field_payee_hint(EN));
        let date_value = self
            .fields
            .get_or("date", &b.door.today())
            .value()
            .to_owned();
        let mut date_field = form::moment(
            &mut b.sel,
            b.door.hour_cycle(),
            "date",
            &words::field_date(EN),
            wire::RoomMoment {
                kind: wire::RoomMomentKind::Day as i32,
                value: date_value.clone(),
                display: crate::kit::civil::day_month(EN, &date_value),
                ..wire::RoomMoment::default()
            },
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
            b.door.hour_cycle(),
            "value_date",
            &words::field_value_date(EN),
            wire::RoomMoment {
                kind: wire::RoomMomentKind::Day as i32,
                value: value_date_value.clone(),
                display: if value_date_value.is_empty() {
                    words::value_date_same(EN)
                } else {
                    crate::kit::civil::day_month(EN, &value_date_value)
                },
                ..wire::RoomMoment::default()
            },
        );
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
                let cat_opts: Vec<wire::RoomOption> = categories
                    .iter()
                    .map(|c| blocks::option(&c.id, &c.title, c.id == sp.category_id))
                    .collect();
                let cat_field = form::choice(
                    &mut b.sel,
                    &format!("split_cat_{key}"),
                    &words::field_category(EN),
                    wire::RoomChoiceStyle::Menu,
                    cat_opts,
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
                form::group(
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
        if !self.splits.is_empty() {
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
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));

        let mut fields = vec![direction_field.build(), amount_field.build()];
        fields.push(title_field.build());
        if self.editing_id.is_none() && self.splits.is_empty() {
            let mut options = vec![blocks::option(
                "",
                &words::field_none(EN),
                self.category_id.is_empty(),
            )];
            options.extend(
                categories
                    .iter()
                    .map(|c| blocks::option(&c.id, &c.title, c.id == self.category_id)),
            );
            fields.push(
                form::choice(
                    &mut b.sel,
                    "category",
                    &words::field_category(EN),
                    wire::RoomChoiceStyle::Menu,
                    options,
                )
                .build(),
            );
        }
        match account_field {
            Some(account_field) => fields.push(account_field.build()),
            None => fields.push(
                form::item_pick(
                    &mut b.sel,
                    "add_account",
                    &words::field_account(EN),
                    &words::add_account_row(EN),
                    "account",
                )
                .build(),
            ),
        }
        fields.push(date_field.build());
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
        let mut content = vec![form::stacked(form::form(fields, repeats, save))];
        if self.more && self.editing_id.is_none() {
            let mut import = blocks::action(
                &mut b.sel,
                "new/import",
                &words::import_instead(EN),
                "",
                Handler::Open(IMPORT_CSV.to_owned()),
            );
            import.link = true;
            content.push(blocks::action_stack(vec![import]));
        }
        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(picked) = super::mention::pick(&mut self.fields, "memo", tag) {
            if picked {
                self.dirty = true;
                self.persist_draft(e.door);
            }
            return Outcome::default();
        }
        match tag {
            "add_account" => Outcome::push(NEW_ACCOUNT),
            "more" => {
                if let Input::Flag(on) = input {
                    self.more = *on;
                }
                Outcome::default()
            }
            "category" => {
                if let Input::Option(opt) = input {
                    self.category_id.clone_from(opt);
                    self.category_chosen = true;
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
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
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "direction" => {
                if let Input::Option(opt) = input {
                    let is_income = opt == "income";
                    if self.raw_amount_minor.is_some() && is_income != self.is_income {
                        self.edit = AmountEdit::TooLarge;
                    } else {
                        self.is_income = is_income;
                        self.splits_edited |= !self.splits.is_empty();
                        self.dirty = true;
                        self.persist_draft(e.door);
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
                    self.fields.set_str(tag, text);
                    self.fields.read_trigger(tag);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "split:add" => {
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
                    && let Some(split) = self.splits.get_mut(&id)
                    && let Input::Option(opt) = input
                {
                    split.category_id = opt.clone();
                } else if let Some(id) = key("split_amt_")
                    && let Some(split) = self.splits.get_mut(&id)
                    && let Some(magnitude) = split.edit.magnitude(input, &self.currency)
                {
                    split.amount_minor = magnitude;
                    split.raw_amount_minor = None;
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
        let signed = self.raw_amount_minor.unwrap_or_else(|| {
            if self.is_income {
                self.amount_minor
            } else {
                -self.amount_minor
            }
        });
        let sign_mult: i64 = if self.is_income { 1 } else { -1 };

        let splits_json: Vec<Value> = self
            .splits
            .values()
            .filter(|split| split.complete())
            .map(|s| {
                let amount_minor = s
                    .raw_amount_minor
                    .unwrap_or_else(|| s.amount_minor * sign_mult);
                let mut obj = json!({
                    "category_id": s.category_id,
                    "amount_minor": amount_minor,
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
                "amount_minor": signed,
                "status": self.status,
            });
            if let Some(obj) = input.as_object_mut() {
                if self.raw_amount_minor.is_some() {
                    obj.remove("amount_minor");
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
                if self.splits_edited {
                    obj.insert("splits".to_owned(), Value::Array(splits_json));
                }
            }
            let done = match e.door.act(&Act::new("txn.edit", input)) {
                Ok(done) => done,
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            save_last_used_account(e.door, &self.account_id);
            Outcome {
                nav: super::screen::Nav::Pop,
                status: Some(super::screen::Status {
                    sentence: words::txn_saved(EN),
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
                "amount_minor": signed,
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
                } else if !self.category_id.is_empty() {
                    obj.insert("category_id".to_owned(), json!(self.category_id));
                }
            }
            match e.door.act(&Act::new("txn.add", input)) {
                Ok(done) => {
                    save_last_used_account(e.door, &self.account_id);
                    self.clear_draft(e.door);
                    Outcome {
                        nav: super::screen::Nav::Pop,
                        status: Some(super::screen::Status {
                            sentence: words::txn_saved(EN),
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
    }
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
    ofx_statement: Option<usize>,
    file_label: String,
    import_rows: Vec<ImportRow>,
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
            ofx_statement: None,
            file_label: "statement.csv".to_owned(),
            import_rows: Vec::new(),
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

    /// The Import start page: the file card, the privacy line and what happens next.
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
            .title(&words::csv_start_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "section/invite", &words::csv_start_heading(EN))
                    .style(wire::RoomSectionStyle::Card)
                    .blocks(vec![
                        blocks::prose(&words::csv_start_body(EN)),
                        blocks::action_stack(vec![pick]),
                        blocks::prose(&words::csv_start_privacy(EN)),
                    ])
                    .into_block(),
                blocks::section(&mut b.sel, "section/next", &words::csv_next_heading(EN))
                    .style(wire::RoomSectionStyle::Card)
                    .block(blocks::prose(&words::csv_next_body(EN)))
                    .into_block(),
            ])
            .build()
    }

    /// The statement as the board summarises it: the account with the file's dates, money in and
    /// out and the closing balance, then the row counts.
    fn summary(
        statement: &statement_import::Statement,
        account: &str,
        currency: &str,
        known: &BTreeSet<String>,
    ) -> Vec<wire::RoomBlock> {
        let readable: Vec<&ImportRow> = statement.readable().map(|(_, row)| row).collect();
        let (inflow, outflow) = readable
            .iter()
            .fold((0_i64, 0_i64), |(inflow, outflow), row| {
                let signed = row.signed_minor();
                if signed > 0 {
                    (inflow.saturating_add(signed), outflow)
                } else {
                    (inflow, outflow.saturating_add(signed.saturating_neg()))
                }
            });
        let first = readable.iter().map(|row| row.posted_on.as_str()).min();
        let last = readable.iter().map(|row| row.posted_on.as_str()).max();
        let mut columns = vec![
            wire::RoomFigureColumn {
                label: words::overview_in(EN),
                value: fmt_minor(inflow, currency),
                tone: wire::RoomTone::Neutral as i32,
            },
            wire::RoomFigureColumn {
                label: words::overview_out(EN),
                value: fmt_minor(outflow, currency),
                tone: wire::RoomTone::Neutral as i32,
            },
        ];
        if let Some(checkpoint) = &statement.checkpoint {
            columns.push(wire::RoomFigureColumn {
                label: words::csv_statement_balance(EN),
                value: fmt_minor(checkpoint.balance_minor, currency),
                tone: wire::RoomTone::Neutral as i32,
            });
        }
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
        let unreadable = statement.rows.len() - readable.len();
        let already = readable
            .iter()
            .filter(|row| known.contains(&row.external_id))
            .count();
        let count = |label: String, n: usize| wire::RoomFigureColumn {
            label,
            value: n.to_string(),
            tone: wire::RoomTone::Neutral as i32,
        };
        vec![
            blocks::figure_block(wire::RoomFigure {
                compact: true,
                label: account.to_owned(),
                trailing: match (first, last) {
                    (Some(first), Some(last)) => fill(
                        &words::csv_range(EN),
                        &[
                            ("from", &crate::kit::civil::short_date(EN, first)),
                            ("to", &crate::kit::civil::short_date(EN, last)),
                        ],
                    ),
                    _ => String::new(),
                },
                columns,
                ..Default::default()
            }),
            blocks::figure_block(wire::RoomFigure {
                columns: vec![
                    count(words::csv_new(EN), readable.len() - already),
                    count(words::csv_already_in(EN), already),
                    count(words::csv_twice(EN), twice),
                    wire::RoomFigureColumn {
                        tone: if unreadable > 0 {
                            wire::RoomTone::Alert
                        } else {
                            wire::RoomTone::Neutral
                        } as i32,
                        ..count(words::csv_cant_read(EN), unreadable)
                    },
                ],
                ..Default::default()
            }),
        ]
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
        statement_csv::read_csv(&bytes, &options).map_err(|error| error.to_string())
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
        self.import_checkpoint = None;
        self.import_layout = None;
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, IMPORT_CSV)
                    .title(&words::csv_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if !self.loaded {
            self.loaded = true;
            self.account_id = last_used_account(b.door)
                .filter(|id| accounts.iter().any(|account| &account.id == id))
                .or_else(|| accounts.first().map(|account| account.id.clone()))
                .unwrap_or_default();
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
                        return room(wire::RoomKind::Sheet, IMPORT_CSV)
                            .title(&words::csv_title(EN))
                            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                            .build();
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
                    return room(wire::RoomKind::Sheet, IMPORT_CSV)
                        .title(&words::csv_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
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
                            return room(wire::RoomKind::Sheet, IMPORT_CSV)
                                .title(&words::csv_title(EN))
                                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                                .build();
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
                Ok(parsed) => statement = Some(parsed),
                Err(error) => parse_error = Some(error),
            }
        }

        let mut blocks_out = Vec::new();
        let choose_another = blocks::action(
            &mut b.sel,
            "csv/pick",
            &words::csv_choose_another(EN),
            "",
            Handler::Tag("csv:pick".to_owned()),
        );
        let file_row = blocks::still_row(&mut b.sel, "csv/file", &self.file_label)
            .meta(&words::csv_file_kinds(EN))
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
                options,
                "csv:account",
            )));
        }

        blocks_out.push(
            blocks::section(&mut b.sel, "section/file", &words::csv_file_heading(EN))
                .trailing(choose_another)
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
            if let Some(question) = parsed.question.as_ref() {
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
                let known = match known_lines(b, &self.account_id, &rows) {
                    Ok(known) => known,
                    Err(refused) => {
                        return room(wire::RoomKind::Sheet, IMPORT_CSV)
                            .title(&words::csv_title(EN))
                            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                self.import_rows = rows;
                new_row_count = u64::try_from(
                    self.import_rows
                        .iter()
                        .filter(|row| !known.contains(&row.external_id))
                        .count(),
                )
                .unwrap_or_default();
                if new_row_count == 0 && !self.import_rows.is_empty() {
                    blocks_out.push(blocks::prose(&words::csv_no_new_rows(EN)));
                }
                blocks_out.extend(Self::summary(&parsed, account_title, &currency, &known));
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
                            .meta(&crate::kit::civil::short_date(EN, &read.posted_on))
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
                        blocks::section(&mut b.sel, "section/preview", "")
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
        if has_input {
            let mut start_over = blocks::action(
                &mut b.sel,
                "csv/reset",
                &words::csv_start_over(EN),
                "",
                Handler::Tag("csv:reset".to_owned()),
            );
            start_over.link = true;
            blocks_out.push(blocks::action_stack(vec![start_over]));
        }

        let mut frame = room(wire::RoomKind::PushedPage, IMPORT_CSV)
            .title(&if choosing_statement && self.ofx_statement.is_none() {
                words::csv_choose_account_title(EN)
            } else {
                words::csv_title(EN)
            })
            .back(&mut b.sel, &words::title(EN))
            .foot(import)
            .foot_text("", &explanation);
        if !has_input {
            frame = frame.subtitle(&words::csv_eyebrow(EN));
        }
        frame.ready(blocks_out).build()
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
            "csv:reset" => {
                self.import_result = None;
                self.picked_bytes.clear();
                self.picked_kind.clear();
                self.date_order = None;
                self.sign_choice = None;
                self.ofx_statement = None;
                self.remember_layout = false;
                Outcome::default()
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
                            Ok(bytes) if !bytes.is_empty() => bytes,
                            _ => return Outcome::refuse(&shared::attachment_unavailable(EN)),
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
                        self.date_order = None;
                        self.sign_choice = None;
                        self.ofx_statement = None;
                        self.remember_layout = false;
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
            "csv:cancel" => Outcome::pop(),
            "csv:import" => {
                if self.import_rows.is_empty() || self.account_id.is_empty() {
                    return Outcome::refuse(&words::csv_no_rows(EN));
                }
                let rows = self
                    .import_rows
                    .iter()
                    .map(|row| {
                        json!({
                            "external_id": row.external_id,
                            "posted_on": row.posted_on,
                            "amount_minor": row.signed_minor(),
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
                    command["checkpoint"] = json!({"as_of": checkpoint.as_of, "balance_minor": checkpoint.balance_minor});
                }
                if self.remember_layout
                    && let Some(layout) = &self.import_layout
                {
                    command["layout"] = json!(layout);
                }
                match e.door.act(&Act::new("txn.import", command)) {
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
                            changed,
                            tally,
                            account: self.import_into.0.clone(),
                            undo_at: (changed && done.undo).then(|| e.door.undo_generation()),
                        });
                        self.picked_bytes.clear();
                        Outcome {
                            status: changed.then(|| super::screen::Status {
                                sentence: words::csv_imported_rows(EN, tally[0]),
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

/// What the import did, as `MoneyImportDone` and `MoneyImportUnchanged` draw it.
struct ImportDone {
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
        if added > 0 {
            fill(&words::csv_done_added(EN, added), &[("account", account)])
        } else if self.changed {
            fill(
                &words::csv_done_updated(EN, matched + updated),
                &[("account", account)],
            )
        } else if unchanged > 0 {
            fill(
                &words::csv_done_duplicate(EN),
                &[("file", file), ("account", account)],
            )
        } else {
            fill(&words::csv_done_unchanged(EN), &[("account", account)])
        }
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
                blocks::prose(&self.sentence(file)),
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
    Off(String, i64),
}

impl AccountsRoom {
    fn failed(b: &mut Build<'_>, why: &str) -> wire::Room {
        room(wire::RoomKind::PushedPage, ACCOUNTS)
            .title(&words::accounts_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .failed(&mut b.sel, why, &shared::kit_retry(EN))
            .build()
    }

    /// The posted total after `day`, or `None` when the read refuses.
    fn after(b: &mut Build<'_>, account: &str, day: &str) -> Result<i64, String> {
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

    fn line(
        b: &mut Build<'_>,
        acc: reads::AccountSummary,
        masks: &[reads::AccountImportRef],
    ) -> Result<AccountLine, String> {
        let opened = acc.opening_on.clone().unwrap_or_default();
        let since_open = Self::after(b, &acc.id, &opened)?;
        let balance = acc
            .opening_minor
            .checked_add(since_open)
            .ok_or_else(|| shared::read_failed(EN))?;
        let checkpoints = b
            .run(&reads::CHECKPOINTS, &Args::new().text("account", &acc.id))
            .map_err(|refused| refused.0)?
            .rows;
        let statement = match checkpoints.into_iter().find(|cp| cp.day >= opened) {
            None => Statement::None,
            Some(cp) => {
                let after_cp = Self::after(b, &acc.id, &cp.day)?;
                let then = balance - after_cp;
                let day = crate::kit::civil::short_date(EN, &cp.day);
                if then == cp.balance_minor {
                    Statement::Matches(day)
                } else {
                    Statement::Off(day, (then - cp.balance_minor).abs())
                }
            }
        };
        let mask = masks
            .iter()
            .find(|m| m.account_id == acc.id)
            .and_then(|m| m.external_ref.as_deref())
            .map(|r| r.chars().filter(char::is_ascii_digit).collect::<String>())
            .filter(|digits| digits.len() >= 4)
            .map(|digits| format!("····{}", &digits[digits.len() - 4..]));
        Ok(AccountLine {
            acc,
            balance,
            mask,
            statement,
        })
    }

    fn row(sel: &mut Sel, line: &AccountLine) -> wire::RoomBlock {
        let acc = &line.acc;
        let mut about: Vec<String> = Vec::new();
        if let Some(mask) = &line.mask {
            about.push(mask.clone());
        }
        about.push(account_type_label(&acc.account_type));
        about.push(acc.currency.clone());
        if acc.archived_at.is_some() {
            about.push(words::account_closed(EN));
        }
        let statement = match &line.statement {
            Statement::None => words::statement_none(EN),
            Statement::Matches(day) => fill(&words::statement_matches(EN), &[("day", day)]),
            Statement::Off(day, _) => fill(&words::statement_off(EN), &[("day", day)]),
        };
        let mut row = blocks::row(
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
        );
        if let Statement::Off(_, gap) = &line.statement {
            row = row.chip(blocks::chip(
                &fmt_minor(*gap, &acc.currency),
                wire::RoomTone::Warning,
            ));
        }
        row.into_block()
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
                &words::accounts_empty_title(EN),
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
            caption: words::net_worth_note(EN),
            ..Default::default()
        };
        if let [(currency, total)] = worth.as_slice() {
            figure.value = fmt_minor(*total, currency);
        } else {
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

        for (on_budget, id, heading) in [
            (true, "section/on-budget", words::accounts_on_budget(EN)),
            (false, "section/off-budget", words::accounts_off_budget(EN)),
        ] {
            let rows: Vec<wire::RoomBlock> = lines
                .iter()
                .filter(|l| l.acc.on_budget == on_budget)
                .map(|l| Self::row(&mut b.sel, l))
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
    editing: Option<String>,
    fields: Fields,
    account_type: String,
    default_currency: String,
    loaded: bool,
    dirty: bool,
    drafted: bool,
}

impl Default for AccountForm {
    fn default() -> Self {
        Self {
            editing: None,
            fields: Fields::default(),
            account_type: AccountType::Checking.as_str().to_owned(),
            default_currency: String::new(),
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
        } else {
            words::new_account_title(EN)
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
            self.account_type = account.account_type;
        }
        Ok(true)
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
            || NEW_ACCOUNT.to_owned(),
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
                            "",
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
                self.drafted = self.fields.get("title").is_some()
                    || self.fields.get("currency").is_some()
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
        );
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: !self.fields.get_or("title", "").value().trim().is_empty(),
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));
        room(wire::RoomKind::Editor, &self.key())
            .title(&self.title())
            .ready(vec![form::form(
                vec![name.build(), kind.build(), currency.build(), number.build()],
                Vec::new(),
                save,
            )])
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
                let title = self.fields.get_or("title", "").value().trim().to_owned();
                let number = self.fields.get_or("number", "").value().trim().to_owned();
                if let Some(id) = &self.editing {
                    let edit = Act::new(
                        "account.edit",
                        json!({
                            "id": id,
                            "title": title,
                            "type": self.account_type,
                            "external_ref": Some(number).filter(|number| !number.is_empty()),
                        }),
                    );
                    return match e.door.act(&edit) {
                        Ok(done) => Outcome {
                            nav: super::screen::Nav::Pop,
                            ..Outcome::done(&words::account_saved(EN), done.undo)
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
                let mut input = json!({
                    "id": id,
                    "title": title,
                    "type": self.account_type,
                    "currency": currency,
                });
                if !number.is_empty() {
                    input["external_ref"] = json!(number);
                }
                match e.door.act(&Act::new("account.add", input)) {
                    Ok(done) => {
                        save_last_used_account(e.door, &id);
                        self.clear_draft(e.door);
                        Outcome {
                            nav: super::screen::Nav::Answer(id),
                            ..Outcome::done(&words::account_saved(EN), done.undo)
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
                    "",
                    None,
                )])
                .build();
        };

        let after = acc.opening_on.as_deref().unwrap_or("");
        let bal = match b.run(
            &reads::ACCOUNT_BALANCE,
            &Args::new()
                .text("account", &self.id)
                .text("after_day", after),
        ) {
            Ok(answer) => answer
                .rows
                .into_iter()
                .next()
                .unwrap_or(reads::AccountBalance {
                    total_minor: 0,
                    txn_count: 0,
                }),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(balance) = acc.opening_minor.checked_add(bal.total_minor) else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::accounts_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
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
            Handler::Open(format!("money/account/{}/trash-confirm", self.id))
        } else {
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back())
        };
        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            trash_handler,
        );
        trash_item.destructive = true;
        let menu = blocks::menu(
            "account/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/edit",
                        &words::edit_account_title(EN),
                        Handler::Open(format!("money/account/{}/edit", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/currency",
                        &words::menu_currency(EN),
                        Handler::Open(format!("money/account/{}/currency", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/checkpoint",
                        &words::menu_checkpoint(EN),
                        Handler::Open(format!("money/account/{}/checkpoint", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/archive",
                        &if archived {
                            words::menu_unarchive(EN)
                        } else {
                            words::menu_archive(EN)
                        },
                        Handler::Act(archive_act),
                    ),
                    trash_item,
                ],
            )],
            &mut b.sel,
        );

        let mut hero = blocks::hero(&acc.title)
            .noun(&account_type_label(&acc.account_type))
            .line(&fmt_minor(balance, &acc.currency))
            .line(&acc.currency);
        if archived {
            hero = hero.chip(blocks::chip(
                &words::archived_chip(EN),
                wire::RoomTone::Neutral,
            ));
        }

        let mut blocks_out = vec![
            hero.block(),
            blocks::figure(
                &words::account_balance_label(EN),
                &fmt_minor(balance, &acc.currency),
                &words::txn_count(EN, u64::try_from(line_count).unwrap_or(0)),
                wire::RoomTone::Neutral,
            ),
        ];

        if !checkpoints.is_empty() {
            let cp_rows: Vec<wire::RoomBlock> = checkpoints
                .iter()
                .map(|cp| {
                    blocks::still_row(&mut b.sel, &format!("cp/{}", cp.day), &day_words(&cp.day))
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
                    blocks::row(
                        &mut b.sel,
                        &format!("txn/{}", t.id),
                        &t.title,
                        Handler::Open(format!("money/txn/{}", t.id)),
                    )
                    .meta(&day_words(&t.posted_on))
                    .amount(
                        &fmt_minor(t.amount_minor, &t.currency),
                        wire::RoomTone::Neutral,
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
            .back(&mut b.sel, &words::accounts_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .ready(blocks_out)
            .build()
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
                                "",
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
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &fill(&words::currency_confirm_title(EN), &[("currency", wanted)]),
                    body: &fill(&words::currency_confirm_body(EN), &[("currency", wanted)]),
                    warning: "",
                    confirm_label: &words::currency_confirm_action(EN),
                    confirm: Handler::Tag("currency:apply".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Tag("currency:back".to_owned()),
                },
            );
            return sheet.ready(vec![confirm]).build();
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
        let rest: Vec<wire::RoomBlock> = CURRENCY_CODES
            .iter()
            .filter(|(code, name)| !first.iter().any(|held| held == code) && found(code, name))
            .map(|(code, name)| Self::row(sel, code, name, *code == self.held))
            .collect();
        if firsts.is_empty() && rest.is_empty() {
            content.push(blocks::empty(
                glyph("Search", "app.money"),
                &words::empty_search_title(EN),
                &fill(
                    &words::currency_no_match(EN),
                    &[("term", b.ui.fields.value("search").unwrap_or("").trim())],
                ),
                None,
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
            b.door.hour_cycle(),
            "day",
            &words::field_date(EN),
            wire::RoomMoment {
                kind: wire::RoomMomentKind::Day as i32,
                display: crate::kit::civil::short_day(EN, &day_value),
                value: day_value,
                ..wire::RoomMoment::default()
            },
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
            .ready(vec![form::form(
                vec![amt.build(), day.build()],
                Vec::new(),
                save,
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "balance" => {
                if let Some(minor) = self.edit.read(input, &self.currency) {
                    self.balance_minor = minor;
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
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
                    "checkpoint.record",
                    json!({
                        "account_id": self.id,
                        "day": day,
                        "balance_minor": self.balance_minor,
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

struct TrashAccountConfirm {
    id: String,
}

impl RoomScreen for TrashAccountConfirm {
    fn key(&self) -> String {
        format!("money/account/{}/trash-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let name = match b.run(&reads::ACCOUNT_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => match answer.rows.into_iter().next() {
                Some(account) => account.title,
                None => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::accounts_title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                }
            },
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::accounts_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let count = match b.run(
            &reads::ACCOUNT_LINES,
            &Args::new().text("account", &self.id),
        ) {
            Ok(answer) => answer
                .rows
                .into_iter()
                .next()
                .map_or(0, |head| u64::try_from(head.count).unwrap_or(0)),
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::accounts_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let title = fill(&words::trash_account_title(EN), &[("name", &name)]);
        let body = fill(&words::trash_account_body(EN, count), &[("name", &name)]);
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &shared::trash_move(EN),
                confirm: Handler::Tag("trash:yes".to_owned()),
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
        if tag == "trash:yes" {
            return match e
                .door
                .act(&Act::new("entity.trash", json!({ "ids": [self.id] })))
            {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Replace(ACCOUNTS.to_owned()),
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

#[derive(Default)]
struct BudgetsRoom {
    edit: AmountEdit,
    year_month: Option<(i32, u32)>,
    category_id: String,
    amount_minor: i64,
    currency: String,
    carry: bool,
    typed: bool,
}

impl BudgetsRoom {
    fn ym(&mut self, now_ms: i64) -> (i32, u32) {
        *self.year_month.get_or_insert_with(|| current_ym(now_ms))
    }
}

impl RoomScreen for BudgetsRoom {
    fn key(&self) -> String {
        BUDGETS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (year, month) = self.ym(b.door.now_ms());
        let month_key = ym_string(year, month);
        let month_label = short_month_label(year, month);
        let (from_day, to_day) = month_bounds(year, month);
        let order = match currencies(b) {
            Ok(order) => order,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, BUDGETS)
                    .title(&words::more_plans(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let budgets = match read_all_pages(
            b,
            &reads::BUDGETS_FOR_MONTH,
            Args::new().text("month", &month_key),
        ) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, BUDGETS)
                    .title(&words::more_plans(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, BUDGETS)
                    .title(&words::more_plans(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if self.category_id.is_empty()
            && let Some(first) = categories.first()
        {
            self.category_id = first.id.clone();
        }

        let mut blocks_out = Vec::new();
        if budgets.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("Sliders", "app.money"),
                &fill(&words::budgets_empty_title(EN), &[("month", &month_label)]),
                &words::budgets_empty_body(EN),
                None,
            ));
        } else {
            let mut rows = Vec::with_capacity(budgets.len());
            let window = Args::new()
                .text("account", "")
                .text("from_day", &from_day)
                .text("to_day", &to_day);
            let totals = match category_totals(b, &window) {
                Ok(totals) => totals,
                Err(refused) => {
                    return room(wire::RoomKind::PushedPage, BUDGETS)
                        .title(&words::more_plans(EN))
                        .back(&mut b.sel, &words::title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            for bg in &budgets {
                let spending = totals
                    .get(&bg.category_id)
                    .and_then(|group| group.get(&bg.currency));
                let spent = match spending {
                    Some(amount) => match amount.checked_neg() {
                        Some(value) => value.max(0),
                        None => {
                            return room(wire::RoomKind::PushedPage, BUDGETS)
                                .title(&words::more_plans(EN))
                                .back(&mut b.sel, &words::title(EN))
                                .failed(
                                    &mut b.sel,
                                    &shared::read_failed(EN),
                                    &shared::kit_retry(EN),
                                )
                                .build();
                        }
                    },
                    None => 0,
                };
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
                        "{TARGET}/{}/{month_key}/{}",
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
                        &words::budget_carry_on(EN),
                        wire::RoomTone::Accent,
                    ));
                }
                rows.push(row.into_block());
            }
            blocks_out.push(
                blocks::section(&mut b.sel, "section/budgets", &month_title(year, month))
                    .blocks(rows)
                    .into_block(),
            );
        }

        if !categories.is_empty() {
            let cat_opts: Vec<wire::RoomOption> = categories
                .iter()
                .map(|c| blocks::option(&c.id, &c.title, c.id == self.category_id))
                .collect();
            let cat_field = form::choice(
                &mut b.sel,
                "category",
                &words::field_category(EN),
                wire::RoomChoiceStyle::Menu,
                cat_opts,
            );
            if !order.contains(&self.currency) {
                self.currency.clone_from(&order[0]);
            }
            let currency = self.currency.clone();
            let currency_field = (order.len() > 1).then(|| {
                form::choice(
                    &mut b.sel,
                    "currency",
                    &words::field_currency(EN),
                    wire::RoomChoiceStyle::Menu,
                    order
                        .iter()
                        .map(|code| blocks::option(code, &currency_label(code), *code == currency))
                        .collect(),
                )
                .build()
            });
            let amt_field = self.edit.field(
                &mut b.sel,
                "amount",
                &words::field_amount(EN),
                self.amount_minor,
                &currency,
                &fmt_minor(self.amount_minor, &currency),
            );
            let carry_field =
                form::toggle(&mut b.sel, "carry", &words::budget_carry_on(EN), self.carry);
            let save = Save::Explicit(form::explicit(
                &mut b.sel,
                Explicit {
                    save_label: &shared::kit_save(EN),
                    save: Handler::Tag("budget:save".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Back,
                    save_enabled: self.edit.valid()
                        && !self.category_id.is_empty()
                        && self.amount_minor > 0,
                    dirty: self.typed,
                    drafted: false,
                },
            ));
            blocks_out.push(
                blocks::section(&mut b.sel, "section/set", &words::budget_set_heading(EN))
                    .block(form::form(
                        [
                            Some(cat_field.build()),
                            currency_field,
                            Some(amt_field.build()),
                            Some(carry_field.build()),
                        ]
                        .into_iter()
                        .flatten()
                        .collect(),
                        Vec::new(),
                        save,
                    ))
                    .into_block(),
            );
        }

        blocks_out.insert(0, super::money_metrics::plans_switch(&mut b.sel, false));
        room(wire::RoomKind::PushedPage, BUDGETS)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::money_metrics::plans_swap(tag, input, false) {
            return outcome;
        }
        match tag {
            "category" => {
                if let Input::Option(opt) = input {
                    self.category_id = opt.clone();
                }
                Outcome::default()
            }
            "currency" => {
                if let Input::Option(code) = input {
                    self.currency.clone_from(code);
                }
                Outcome::default()
            }
            "amount" => {
                if let Some(minor) = self.edit.read(input, &self.currency) {
                    self.amount_minor = minor.max(0);
                    self.typed = true;
                }
                Outcome::default()
            }
            "carry" => {
                if let Input::Flag(on) = input {
                    self.carry = *on;
                    self.typed = true;
                }
                Outcome::default()
            }
            "budget:save" if self.edit.valid() => {
                let (y, m) = self.ym(e.door.now_ms());
                let month = ym_string(y, m);
                match e.door.act(&Act::new(
                    "budget.set",
                    json!({
                        "category_id": self.category_id,
                        "month": month,
                        "currency": self.currency,
                        "amount_minor": self.amount_minor,
                        "carry": self.carry,
                    }),
                )) {
                    Ok(done) => {
                        self.typed = false;
                        Outcome::done(&words::budget_saved(EN), done.undo)
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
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
        let cat_opts: Vec<wire::RoomOption> = categories
            .iter()
            .map(|c| blocks::option(&c.id, &c.title, c.id == self.category_id))
            .collect();
        let cat_field = form::choice(
            &mut b.sel,
            "category",
            &words::field_category(EN),
            wire::RoomChoiceStyle::Menu,
            cat_opts,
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
            .ready(vec![form::form(
                vec![
                    match_field.build(),
                    text_field.build(),
                    display_field.build(),
                    cat_field.build(),
                ],
                Vec::new(),
                save,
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
        if self.category_id.is_empty()
            && let Some(first) = categories.first()
        {
            self.category_id = first.id.clone();
        }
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
                &words::rules_empty_title(EN),
                &words::rules_empty_body(EN),
                None,
            ));
        } else {
            let rows: Vec<wire::RoomBlock> = all_rules
                .iter()
                .map(|r| {
                    let meta = rule_meta(r);
                    let menu = blocks::menu(
                        &format!("rule/{}/menu", r.id),
                        vec![blocks::menu_section(
                            "",
                            vec![blocks::menu_item(
                                &mut b.sel,
                                &format!("rule/{}/edit", r.id),
                                &words::menu_edit(EN),
                                Handler::Open(format!("money/rule/{}/edit", r.id)),
                            )],
                        )],
                        &mut b.sel,
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("rule/{}", r.id),
                        &r.match_text,
                        Handler::Open(format!("money/rule/{}/edit", r.id)),
                    )
                    .title_mono()
                    .meta(&meta)
                    .chevron()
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
            "category" => {
                if let Input::Option(opt) = input {
                    self.category_id = opt.clone();
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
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
            "rule:add" => {
                let text = self.fields.get_or("text", "").value().trim().to_owned();
                let display = self.fields.get_or("display", "").value().trim().to_owned();
                let id = mint_uuid_v7(e.door.now_ms());
                let mut input = json!({
                    "id": id,
                    "match": self.match_kind,
                    "text": text,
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
            "fields": { "route": NEW_CATEGORY, "name": name },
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
            .ready(vec![form::form(vec![name.build()], Vec::new(), save)])
            .build()
    }
}

/// Categories as the boards group them: one group per parent, in title order, then the
/// categories with neither parent nor children under "No group".
fn category_groups(categories: &[reads::CategoryRow]) -> Vec<(String, Vec<&reads::CategoryRow>)> {
    let is_parent = |id: &str| {
        categories
            .iter()
            .any(|c| c.parent_id.as_deref() == Some(id))
    };
    let mut groups: Vec<(String, Vec<&reads::CategoryRow>)> = categories
        .iter()
        .filter(|c| c.parent_id.is_none() && is_parent(&c.id))
        .map(|parent| {
            let members = categories
                .iter()
                .filter(|c| c.parent_id.as_deref() == Some(parent.id.as_str()))
                .collect();
            (parent.title.clone(), members)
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
        groups.push((words::category_no_group(EN), loose));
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
                &words::categories_empty_title(EN),
                &words::categories_empty_body(EN),
                None,
            ));
        }
        for (index, (heading, members)) in category_groups(&categories).into_iter().enumerate() {
            let rows: Vec<wire::RoomBlock> = members
                .iter()
                .map(|c| {
                    let menu = blocks::menu(
                        &format!("cat/{}/menu", c.id),
                        vec![blocks::menu_section(
                            "",
                            vec![
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("cat/{}/edit", c.id),
                                    &words::menu_edit(EN),
                                    Handler::Open(format!("money/category/{}/edit", c.id)),
                                ),
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("cat/{}/merge", c.id),
                                    &words::menu_merge(EN),
                                    Handler::Open(format!("money/category/{}/merge", c.id)),
                                ),
                            ],
                        )],
                        &mut b.sel,
                    );
                    blocks::still_row(&mut b.sel, &format!("cat/{}", c.id), &c.title)
                        .menu_key(menu)
                        .into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, &format!("section/group/{index}"), &heading)
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(rows)
                    .into_block(),
            );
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
            _ if tag == "cancel" || tag.starts_with("use:") => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "category:add" => {
                let title = self.fields.get_or("name", "").value().trim().to_owned();
                let id = mint_uuid_v7(e.door.now_ms());
                match e.door.act(&Act::new(
                    "category.add",
                    json!({ "id": id, "title": title }),
                )) {
                    Ok(done) => {
                        self.fields.set_str("name", "");
                        self.clear_draft(e.door);
                        let mut outcome = Outcome::done(&words::category_saved(EN), done.undo);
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

struct CategoryEditForm {
    id: String,
    loaded: bool,
    expected_rev: Option<i64>,
    fields: Fields,
    dirty: bool,
}

impl CategoryEditForm {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: false,
            expected_rev: None,
            fields: Fields::default(),
            dirty: false,
        }
    }
}

impl RoomScreen for CategoryEditForm {
    fn key(&self) -> String {
        format!("money/category/{}/edit", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            // Capture the revision before loading any editable category fields.
            let revision = match b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            ) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => None,
            };
            let Some(revision) = revision else {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::categories_title(EN))
                    .back(&mut b.sel, &words::categories_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            let category = match b.run(&reads::CATEGORY_BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(refused) => {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::categories_title(EN))
                        .back(&mut b.sel, &words::categories_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(category) = category else {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::categories_title(EN))
                    .back(&mut b.sel, &words::categories_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            self.expected_rev = Some(revision.seq);
            self.fields.set_str("category-name", &category.title);
            self.loaded = true;
        }

        let name = form::text(
            &mut b.sel,
            &mut self.fields,
            "category-name",
            &words::field_category_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required();
        let typed = self.fields.value("category-name").unwrap_or("").to_owned();
        let (name, free) = super::naming::judged(b, "category", &typed, Some(&self.id), name);
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("category/save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("category/cancel".to_owned()),
                save_enabled: free && !typed.trim().is_empty(),
                dirty: self.dirty,
                drafted: false,
            },
        ));
        let form = form::form(vec![name.build()], Vec::new(), save);
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::category_edit_title(EN))
            .subtitle(&words::category_edit_subtitle(EN))
            .back(&mut b.sel, &words::categories_title(EN))
            .ready(vec![form])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "category-name" => {
                if let Input::Text(text) = input {
                    self.fields.set_str("category-name", text);
                    self.dirty = true;
                }
                Outcome::default()
            }
            "category/cancel" => Outcome::pop(),
            "category/save" => {
                let Some(expected_rev) = self.expected_rev else {
                    return Outcome::refuse(&shared::read_failed(EN));
                };
                let title = self
                    .fields
                    .get_or("category-name", "")
                    .value()
                    .trim()
                    .to_owned();
                match e.door.act(&Act::new(
                    "entity.retitle",
                    json!({
                        "id": self.id,
                        "title": title,
                        "expected_rev": expected_rev,
                    }),
                )) {
                    Ok(done) if done.supersedes_undo => {
                        let mut outcome = Outcome::done(&words::category_renamed(EN), done.undo);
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

#[derive(Clone)]
struct RuleEditSnapshot {
    account_id: Option<String>,
    match_mode: String,
    match_text: String,
    min_minor: Option<i64>,
    max_minor: Option<i64>,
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
            if !centraid_vault::lookups::RuleMatchMode::CODES.contains(&rule.match_mode.as_str()) {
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
            self.expected = Some(RuleEditSnapshot {
                account_id: rule.account_id,
                match_mode: rule.match_mode,
                match_text: rule.match_text,
                min_minor: rule.min_minor,
                max_minor: rule.max_minor,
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
        let category = form::choice(
            &mut b.sel,
            "rule-category",
            &words::field_category(EN),
            wire::RoomChoiceStyle::Menu,
            categories
                .iter()
                .map(|category| {
                    blocks::option(
                        &category.id,
                        &category.title,
                        category.id == self.category_id,
                    )
                })
                .collect(),
        );
        let mut blocks_out = vec![form::form(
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
        )];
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
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::rule_edit_title(EN))
            .subtitle(&words::rule_edit_subtitle(EN))
            .back(&mut b.sel, &words::rules_title(EN))
            .ready(blocks_out)
            .build()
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
            "rule-category" => {
                if let Input::Option(value) = input {
                    self.category_id.clone_from(value);
                    self.dirty = true;
                }
                Outcome::default()
            }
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
                    "match": self.match_kind,
                    "text": text,
                    "category_id": self.category_id,
                    "display_name": if display.is_empty() { Value::Null } else { json!(display) },
                    "position": self.position,
                    "expected_current": {
                        "match_mode": expected.match_mode,
                        "match_text": expected.match_text,
                        "min_minor": expected.min_minor,
                        "account_id": expected.account_id,
                        "max_minor": expected.max_minor,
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
        let rows: Vec<wire::RoomBlock> = categories
            .iter()
            .filter(|c| c.id != self.id)
            .map(|c| {
                blocks::row(
                    &mut b.sel,
                    &format!("merge/{}", c.id),
                    &c.title,
                    Handler::Open(format!("money/category/{}/merge/{}", self.id, c.id)),
                )
                .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::category_merge_title(EN))
            .back(&mut b.sel, &words::categories_title(EN))
            .ready(vec![
                blocks::section(
                    &mut b.sel,
                    "section/pick",
                    &fill(&words::category_merge_pick(EN), &[("name", &name)]),
                )
                .blocks(rows)
                .into_block(),
            ])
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

fn menu_page(b: &mut Build<'_>, key: &str, title: &str, rows: Vec<wire::RoomBlock>) -> wire::Room {
    let section = blocks::section(&mut b.sel, "section/pages", "").blocks(rows);
    room(wire::RoomKind::PushedPage, key)
        .title(title)
        .back(&mut b.sel, &words::title(EN))
        .ready(vec![section.into_block()])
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
        menu_page(b, CATEGORIES_RULES, &words::more_categories_rules(EN), rows)
    }
}

/// Statements in, the ledger out.
struct ImportExportRoom;

impl RoomScreen for ImportExportRoom {
    fn key(&self) -> String {
        IMPORT_EXPORT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let rows = vec![
            menu_row(
                &mut b.sel,
                "page/import",
                &words::more_import_csv(EN),
                &words::more_import_meta(EN),
                "Download",
                Handler::Open(IMPORT_CSV.to_owned()),
            ),
            menu_row(
                &mut b.sel,
                "page/export",
                &words::more_export(EN),
                &words::more_export_meta(EN),
                "Upload",
                Handler::Tag("page:export".to_owned()),
            ),
        ];
        menu_page(b, IMPORT_EXPORT, &words::more_import_export(EN), rows)
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(out) = super::export::handle(e, tag, input) {
            return out;
        }
        if tag == "page:export" {
            return super::export::ask(
                "txn.export_csv",
                json!({}),
                &shared::owner_reason_export(EN),
            );
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct MoneyTrash {
    loaded: usize,
}

impl RoomScreen for MoneyTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.pages(
            &reads::TRASH,
            &Args::new(),
            self.loaded.max(50),
            LastPage::Keep,
        ) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_entry(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if answer.rows.is_empty() {
            vec![blocks::empty(
                glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                "",
                None,
            )]
        } else {
            let rows: Vec<wire::RoomTrashRow> = answer
                .rows
                .iter()
                .map(|row| {
                    let erases = super::said::trash_line(EN, b.door, &row.purge_at);
                    let meta = if row.kind == "account" {
                        format!("{} · {erases}", words::field_account(EN))
                    } else {
                        erases
                    };
                    let title = if row.title.is_empty() {
                        shared::trash_bare_transaction(EN)
                    } else {
                        row.title.clone()
                    };
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [row.id] }))),
                        Handler::Open(format!("money/trash/purge/{}", row.id)),
                    )
                })
                .collect();
            let empty_action = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("money/trash/empty".to_owned()),
            );
            let mut trash = blocks::trash(blocks::glyph("Coin", "money"), rows, Some(empty_action));
            if answer.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
            }
            vec![blocks::trash_block(trash)]
        };
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:trash" {
            self.loaded = self.loaded.max(50).saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("money/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.run(&reads::PURGEABLE, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&shared::trash_purge(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(row) = answer.rows.into_iter().next() else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&shared::trash_purge(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let title = if row.title.trim().is_empty() {
            fill(
                &shared::trash_purge_title(EN),
                &[("noun", &shared::trash_noun_transaction(EN))],
            )
        } else {
            fill(&words::purge_title(EN), &[("name", &row.title)])
        };
        let lines = u64::try_from(row.lines).unwrap_or(0);
        let body = if lines == 0 {
            words::purge_body(EN)
        } else {
            format!(
                "{} {}",
                words::purge_lines(EN, lines),
                words::purge_body(EN)
            )
        };
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("purge:yes".to_owned()),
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
        if tag == "purge:yes" {
            return match e
                .door
                .act(&Act::new("entity.purge", json!({ "id": self.id })))
            {
                Ok(_) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: words::purged(EN),
                        undo: false,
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

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "money/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("empty:yes".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, "money/trash/empty")
            .title(&shared::trash_empty_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "empty:yes" {
            return match e.door.act(&Act::new(
                "entity.empty_trash",
                json!({ "kind": "account", "with_kind": "txn" }),
            )) {
                Ok(_) => Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: words::trash_emptied(EN),
                        undo: false,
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
