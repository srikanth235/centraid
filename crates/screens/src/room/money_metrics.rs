use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{money as reads, reminders};
use centraid_domain::read::{Args, Read, Reader};
use centraid_vault::commands::txn::MATCH_DAYS;

use super::blocks::{self, Confirm};
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::money;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::reminders as task_words;
use crate::strings::{Locale, fill, money as words, shared};
use serde_json::json;

pub const RECURRING: &str = "money/recurring";
pub const REVIEW: &str = "money/review";
pub const DIFFERENT: &str = "money/review/different";
const EN: Locale = Locale::En;

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(RECURRING, || Box::new(RecurringRoom))
        .with(Box::new(|key| {
            let route = key.strip_prefix("money/bill/")?;
            let source = match route {
                "new" => None,
                _ => {
                    let (cadence, id) = route.split_once('/')?;
                    if !matches!(cadence, "weekly" | "monthly") || id.is_empty() || id.contains('/')
                    {
                        return None;
                    }
                    Some((id.to_owned(), cadence == "weekly"))
                }
            };
            Some(Box::new(BillForm {
                source,
                ..BillForm::default()
            }))
        }))
        .exact(REVIEW, || Box::new(ReviewRoom::default()))
        .exact(DIFFERENT, || Box::new(DifferentRoom))
}

fn failed(
    b: &mut Build<'_>,
    kind: wire::RoomKind,
    key: &str,
    title: &str,
    back: &str,
) -> wire::Room {
    room(kind, key)
        .title(title)
        .back(&mut b.sel, back)
        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
        .build()
}

fn walk_pages<R: 'static>(
    reader: &Reader,
    read: &Read<R>,
    args: Args,
    mut consume: impl FnMut(&[R]) -> Result<(), String>,
) -> Result<(), String> {
    let base = args;
    let mut current = base.clone();
    loop {
        let answer = reader
            .run(read, &current)
            .map_err(|error| error.to_string())?;
        consume(&answer.rows)?;
        let Some(next) = answer.next else {
            return Ok(());
        };
        current = base.clone().after(next);
    }
}

/// Budgets and recurring are one page with two segments; picking the other swaps the room.
pub(super) fn plans_switch(sel: &mut Sel, recurring: bool) -> wire::RoomBlock {
    let selector_id = sel.on("plans/switch", Handler::Field("plans".to_owned()));
    blocks::block(wire::room_block::Kind::Choice(wire::RoomChoice {
        selector_id,
        label: words::more_plans(EN),
        label_hidden: true,
        style: wire::RoomChoiceStyle::Segmented as i32,
        options: vec![
            blocks::option("budgets", &words::plans_budgets(EN), !recurring),
            blocks::option("recurring", &words::plans_recurring(EN), recurring),
        ],
        ..wire::RoomChoice::default()
    }))
}

pub(super) fn plans_swap(tag: &str, input: &Input, recurring: bool) -> Option<Outcome> {
    let Input::Option(picked) = input else {
        return None;
    };
    (tag == "plans" && (picked == "recurring") != recurring).then(|| Outcome {
        nav: super::screen::Nav::Swap(if picked == "recurring" {
            RECURRING.to_owned()
        } else {
            money::BUDGETS.to_owned()
        }),
        ..Outcome::default()
    })
}

struct RecurringRoom;

impl RoomScreen for RecurringRoom {
    fn key(&self) -> String {
        RECURRING.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.read(&reads::ACCOUNTS.decl);
        b.read(&reads::RECURRING_OBSERVATIONS.decl);
        b.read(&reminders::OPEN_BILLS.decl);
        let today = b.door.today();
        let from_day =
            centraid_domain::civil::shift_day(&today, -89).unwrap_or_else(|| today.clone());
        let reader = match b.reader() {
            Ok(reader) => reader,
            Err(_) => {
                return failed(
                    b,
                    wire::RoomKind::PushedPage,
                    RECURRING,
                    &words::more_plans(EN),
                    &words::title(EN),
                );
            }
        };
        let Ok(bills) = open_bills(reader) else {
            return failed(
                b,
                wire::RoomKind::PushedPage,
                RECURRING,
                &words::more_plans(EN),
                &words::title(EN),
            );
        };
        let mut candidates: Vec<(String, centraid_domain::apps::money::RecurringCandidate)> =
            Vec::new();
        let accounts = walk_pages(reader, &reads::ACCOUNTS, Args::new(), |accounts| {
            for account in accounts {
                let mut accumulator = reads::RecurringAccumulator::default();
                walk_pages(
                    reader,
                    &reads::RECURRING_OBSERVATIONS,
                    Args::new()
                        .text("account", &account.id)
                        .day("from_day", &from_day)
                        .day("to_day", &today),
                    |rows| {
                        accumulator.push_page(rows);
                        Ok(())
                    },
                )?;
                candidates.extend(
                    accumulator
                        .candidates()
                        .into_iter()
                        .map(|candidate| (account.title.clone(), candidate)),
                );
            }
            Ok(())
        });
        if accounts.is_err() {
            return failed(
                b,
                wire::RoomKind::PushedPage,
                RECURRING,
                &words::more_plans(EN),
                &words::title(EN),
            );
        }
        candidates.sort_by(|(account_a, a), (account_b, b)| {
            (&a.normalized_payee, account_a, &a.currency, a.amount_minor).cmp(&(
                &b.normalized_payee,
                account_b,
                &b.currency,
                b.amount_minor,
            ))
        });
        let content = if candidates.is_empty() {
            vec![blocks::empty(
                blocks::glyph("Repeat", "app.money"),
                &words::recurring_empty_body(EN),
                None,
            )]
        } else {
            let rows = candidates
                .iter()
                .enumerate()
                .map(|(index, (account, candidate))| {
                    let cadence = match candidate.cadence {
                        reads::RecurringCadence::Weekly => words::recurring_weekly(EN),
                        reads::RecurringCadence::Monthly => words::recurring_monthly(EN),
                    };
                    let payments = words::recurring_payments(EN, candidate.occurrences as u64);
                    let meta = fill(
                        &words::recurring_meta(EN),
                        &[
                            ("cadence", &cadence),
                            ("payments", &payments),
                            ("account", account),
                        ],
                    );
                    let frequency = if candidate.cadence == reads::RecurringCadence::Weekly {
                        "weekly"
                    } else {
                        "monthly"
                    };
                    blocks::row(
                        &mut b.sel,
                        &format!("recurring/{index}"),
                        &candidate.display_payee,
                        Handler::Open(format!("money/bill/{frequency}/{}", candidate.source_id)),
                    )
                    .meta(&meta)
                    .amount(
                        &money::fmt_minor(candidate.amount_minor, &candidate.currency),
                        wire::RoomTone::Neutral,
                    )
                    .into_block()
                })
                .collect::<Vec<_>>();
            vec![
                blocks::section(&mut b.sel, "section/recurring", "")
                    .blocks(rows)
                    .into_block(),
            ]
        };
        let mut content = content;
        content.insert(0, plans_switch(&mut b.sel, true));
        if !candidates.is_empty() {
            content.insert(1, blocks::footnote(&words::recurring_basis(EN)));
        }
        let mut rows = vec![
            blocks::row(
                &mut b.sel,
                "bill/new",
                &words::bill_new(EN),
                Handler::Open("money/bill/new".to_owned()),
            )
            .chevron()
            .into_block(),
        ];
        let has_alert = bills.iter().any(|bill| bill.alert);
        for bill in bills {
            let due = bill.due.as_deref().map_or_else(
                || words::bill_no_due(EN),
                |due| {
                    let day = b.door.local_day(due);
                    fill(
                        &words::bill_due(EN),
                        &[("day", &civil::short(EN, &day, &today))],
                    )
                },
            );
            let detail = bill
                .description
                .as_deref()
                .and_then(|text| text.lines().next())
                .filter(|text| !text.is_empty());
            let mut meta = vec![due];
            if !bill.alert {
                meta.push(words::bill_no_alert(EN));
            }
            if let Some(detail) = detail {
                meta.push(detail.to_owned());
            }
            rows.push(
                blocks::row(
                    &mut b.sel,
                    &format!("bill/{}", bill.id),
                    &bill.title,
                    Handler::Open(format!("reminders/task/{}", bill.id)),
                )
                .meta(&meta.join(" · "))
                .chevron()
                .into_block(),
            );
        }
        content.insert(
            1,
            blocks::section(&mut b.sel, "section/bills", "")
                .blocks(rows)
                .into_block(),
        );
        if has_alert && let Some(warning) = super::notify_words::alert_off(b) {
            content.insert(2, warning);
        }
        room(wire::RoomKind::PushedPage, RECURRING)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        if let Some(outcome) = plans_swap(tag, input, true) {
            return outcome;
        }
        if let Some(outcome) = money::handle_band_nav(tag) {
            return outcome;
        }
        Outcome::default()
    }
}

fn open_bills(reader: &Reader) -> Result<Vec<reminders::Bill>, String> {
    let mut bills = Vec::new();
    walk_pages(reader, &reminders::OPEN_BILLS, Args::new(), |rows| {
        bills.extend_from_slice(rows);
        Ok(())
    })?;
    bills.sort_by(|a, b| {
        (a.due.is_none(), &a.due, &a.title).cmp(&(b.due.is_none(), &b.due, &b.title))
    });
    Ok(bills)
}

/// Estimate only the day. The member can correct it and must save before
/// anything is recorded. A bill writes one task, never another transaction.
fn next_payment(last: &str, weekly: bool, today: &str) -> Option<String> {
    let dom = civil::day_of_month_of(last)?;
    // Every source is within the 90-day statement window.
    for step in 1..=14 {
        let day = if weekly {
            civil::plus_days(last, 7 * step)?
        } else {
            super::calendar::shift_month(last, step, dom)
        };
        if day.as_str() >= today {
            return Some(day);
        }
    }
    None
}

#[derive(Default)]
struct BillForm {
    source: Option<(String, bool)>,
    due: String,
    lead_days: i64,
    dirty: bool,
}

impl BillForm {
    fn load(&mut self, b: &mut Build<'_>) -> bool {
        let today = b.door.today();
        let tomorrow = b.door.shift_day(&today, 1);
        if let Some((id, weekly)) = &self.source {
            let Some(txn) = b
                .run(&reads::TXN_BY_ID, &Args::new().text("id", id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .filter(|txn| {
                    txn.entered == "statement" && txn.status == "posted" && txn.amount_minor < 0
                })
            else {
                return false;
            };
            let title = fill(&words::bill_pay(EN), &[("name", &txn.title)]);
            let notes = format!(
                "{} · {}",
                money::fmt_minor(txn.amount_minor.saturating_abs(), &txn.currency),
                txn.account_title
            );
            b.ui.fields.get_or("title", &title);
            b.ui.fields.get_or("notes", &notes);
            self.due = next_payment(&txn.posted_on, *weekly, &today).unwrap_or(tomorrow);
        } else {
            self.due = b.door.shift_day(&today, 2);
        }
        self.lead_days = i64::from(self.alert_available(b.door, 1));
        true
    }

    fn alert_available(&self, door: &dyn Door, lead: i64) -> bool {
        civil::plus_days(&self.due, -lead).is_some_and(|day| {
            format!("{day}T{}", centraid_vault::alerts::DAY_ALERT_TIME) > door.now_local()
        })
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        if !self.alert_available(e.door, self.lead_days) {
            return Outcome::refuse(&words::bill_past(EN));
        }
        let title = e.ui.fields.get_or("title", "").value().trim().to_owned();
        let notes = e.ui.fields.get_or("notes", "").value().trim().to_owned();
        let Ok(reader) = e.door.reader() else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let Ok(bills) = open_bills(&reader) else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let mut linked = std::collections::BTreeSet::new();
        if let Some((source, _)) = &self.source
            && !bills.is_empty()
            && walk_pages(
                &reader,
                &centraid_domain::apps::entity::LINKED,
                Args::new().text("id", source),
                |ids| {
                    linked.extend(ids.iter().cloned());
                    Ok(())
                },
            )
            .is_err()
        {
            return Outcome::refuse(&shared::read_failed(EN));
        }
        if bills.iter().any(|bill| {
            (linked.contains(&bill.id)
                || (bill.title.trim().eq_ignore_ascii_case(&title)
                    && bill.description.as_deref().unwrap_or("").trim() == notes))
                && bill
                    .due
                    .as_deref()
                    .is_some_and(|due| e.door.local_day(due) == self.due)
        }) {
            return Outcome::refuse(&words::bill_duplicate(EN));
        }
        drop(reader);
        let links = self.source.iter().map(|(id, _)| id).collect::<Vec<_>>();
        let act = Act::new(
            "task.add",
            json!({
                "title": title, "description": (!notes.is_empty()).then_some(notes),
                "due": self.due, "reminders": [self.lead_days * 1440],
                "capture": { "tags": ["bill"], "links": links }
            }),
        );
        match e.door.act(&act) {
            Ok(done) => {
                e.door.want_alerts();
                Outcome {
                    nav: super::screen::Nav::Pop,
                    ..Outcome::done(&words::bill_saved(EN), done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for BillForm {
    fn key(&self) -> String {
        match &self.source {
            Some((id, weekly)) => format!(
                "money/bill/{}/{id}",
                if *weekly { "weekly" } else { "monthly" }
            ),
            None => "money/bill/new".to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.due.is_empty() && !self.load(b) {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::bill_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        }
        let named = !b.ui.fields.get_or("title", "").value().trim().is_empty();
        let title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &task_words::field_title(EN),
            wire::RoomTextKind::Line,
            "",
            1000,
        )
        .build();
        let notes = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "notes",
            &task_words::field_notes(EN),
            wire::RoomTextKind::Paragraph,
            "",
            4000,
        )
        .build();
        let mut due = form::moment(
            &mut b.sel,
            b.door,
            "due",
            &task_words::field_due(EN),
            form::When::Day(&self.due),
        );
        let valid = self.alert_available(b.door, self.lead_days);
        if !valid {
            due = due.error(&words::bill_past(EN));
        } else if self.source.is_some() && !self.dirty {
            due = due.note(&words::bill_estimate(EN));
        }
        let time = b.door.time_at(centraid_vault::alerts::DAY_ALERT_TIME);
        let options = [0, 1, 3, 7]
            .into_iter()
            .map(|days| {
                let label = super::reminders::alert_label(days * 1440, true, b.door.hour_cycle());
                blocks::option(&days.to_string(), &label, self.lead_days == days)
            })
            .collect();
        let mut alert = form::choice(
            &mut b.sel,
            "alert",
            &task_words::field_alert(EN),
            wire::RoomChoiceStyle::Menu,
            options,
        );
        if let Some((line, open)) = super::notify_words::alert_note(b) {
            alert = alert.note(&line).accessory(open);
        }
        let save = Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: named && valid,
                dirty: self.dirty,
                drafted: false,
            },
        ));
        let mut fields = vec![title, notes, due.build(), alert.build()];
        form::cards(&mut fields, &["title", "due"]);
        let mut content = vec![
            form::ready_to_type(form::form(fields, Vec::new(), save), self.source.is_none()),
            blocks::footnote(&fill(&words::bill_tip(EN), &[("time", &time)])),
        ];
        if let Some(day) = civil::plus_days(&self.due, -self.lead_days)
            && let Some(hint) = super::notify_words::window_hint(b.door, &day)
        {
            content.push(blocks::footnote(&hint));
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::bill_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        match (tag, input) {
            ("cancel", _) => return Outcome::pop(),
            ("save", _) => return self.save(e),
            ("title" | "notes", Input::Text(_)) => (),
            ("due", Input::Moment(day) | Input::Text(day)) => self.due.clone_from(day),
            ("alert", Input::Option(lead)) => {
                if let Ok(days @ (0 | 1 | 3 | 7)) = lead.parse::<i64>() {
                    self.lead_days = days;
                }
            }
            _ => return Outcome::default(),
        }
        self.dirty = true;
        Outcome::default()
    }
}

/// A hand line and the first statement line that may be the same payment.
struct Pair {
    hand: reads::MatchProposalRow,
    account: String,
    statement: reads::MatchCandidate,
}

/// Hand lines with at least one possible statement partner, across every account.
fn proposals(b: &mut Build<'_>) -> Result<Vec<(String, reads::MatchProposalRow)>, String> {
    let accounts = money::read_all_app_pages(b, &reads::ACCOUNTS).map_err(|refused| refused.0)?;
    let mut found = Vec::new();
    for account in accounts {
        let args = Args::new()
            .text("account", &account.id)
            .int("days", MATCH_DAYS);
        let rows =
            money::read_all_pages(b, &reads::MATCH_PROPOSALS, args).map_err(|refused| refused.0)?;
        found.extend(rows.into_iter().map(|row| (account.title.clone(), row)));
    }
    Ok(found)
}

/// What the Activity banner counts and To review lists.
pub(super) fn review_count(b: &mut Build<'_>) -> Option<u64> {
    let accounts = money::read_all_app_pages(b, &reads::ACCOUNTS).ok()?;
    let archived = money::read_all_app_pages(b, &reads::ACCOUNTS_ARCHIVED).ok()?;
    let mut total = i64::try_from(money::waiting_count(b)?).ok()?;
    for account in &accounts {
        let args = Args::new()
            .text("account", &account.id)
            .int("days", MATCH_DAYS);
        total += b
            .run(&reads::MATCH_PROPOSAL_COUNT, &args)
            .ok()?
            .rows
            .first()
            .map_or(0, |count| count.0);
    }
    for account in accounts.iter().chain(&archived) {
        total += b
            .run(
                &reads::REVIEW_UNCATEGORISED_COUNT,
                &Args::new().text("account", &account.id),
            )
            .ok()?
            .rows
            .first()
            .map_or(0, |count| count.0);
    }
    u64::try_from(total).ok()
}

#[derive(Default)]
struct ReviewRoom {
    loaded: usize,
    /// The pair whose Same is being asked about: hand line, statement line.
    asking: Option<(String, String)>,
}

impl ReviewRoom {
    fn page_size(&self) -> usize {
        self.loaded.max(50)
    }

    fn content(&self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let lines = b
            .reload(&reads::REVIEW_UNCATEGORISED, &Args::new(), self.page_size())
            .map_err(|refused| refused.0)?;
        let found = proposals(b)?;
        let held = found.len();
        let mut pairs = Vec::new();
        for (account, hand) in found.into_iter().take(self.page_size()) {
            let args = Args::new()
                .text("hand", &hand.hand_id)
                .int("days", MATCH_DAYS);
            let statement = b
                .run(&reads::MATCH_CANDIDATES, &args)
                .map_err(|refused| refused.0)?
                .rows
                .into_iter()
                .next();
            if let Some(statement) = statement {
                pairs.push(Pair {
                    hand,
                    account,
                    statement,
                });
            }
        }
        let dismissed = money::read_all_app_pages(b, &reads::MATCH_DISMISSALS)
            .map_err(|refused| refused.0)?
            .len();
        let mut content = Vec::new();
        content.extend(money::waiting_row(b));
        let more_lines = lines.next.is_some();
        if !lines.rows.is_empty() {
            let rows: Vec<wire::RoomBlock> = lines
                .rows
                .iter()
                .map(|line| {
                    let meta = format!(
                        "{} · {}",
                        crate::kit::civil::short(EN, &line.posted_on, &b.door.today()),
                        money::flow_look(line.amount_minor, &line.currency).0
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("review/line/{}", line.id),
                        &money::payee(&line.title),
                        Handler::Open(format!("money/txn/{}", line.id)),
                    )
                    .meta(&meta)
                    .trailing_key(
                        &mut b.sel,
                        &format!("review/category/{}", line.id),
                        &words::choose_category(EN),
                        Handler::Open(format!("money/txn/{}/category", line.id)),
                    )
                    .into_block()
                })
                .collect();
            let mut section = blocks::section(
                &mut b.sel,
                "section/review/category",
                &words::review_need_category(EN),
            )
            .blocks(rows);
            if more_lines {
                section = section.next_page(&mut b.sel, "section/review/category/next");
            }
            content.push(section.into_block());
        }
        if !pairs.is_empty() {
            let mut heading = blocks::section(
                &mut b.sel,
                "section/review/same",
                &words::review_same_payment(EN),
            )
            .blocks(vec![blocks::footnote(&words::review_same_note(EN))]);
            if held > self.page_size() {
                heading = heading.next_page(&mut b.sel, "section/review/same/next");
            }
            content.push(heading.into_block());
            for pair in &pairs {
                content.push(pair_card(b, pair));
            }
        }
        if content.is_empty() && dismissed == 0 {
            content.push(blocks::empty(
                blocks::glyph("Coin", "app.money"),
                &words::review_empty_title(EN),
                None,
            ));
        }
        if dismissed > 0 {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "review/different",
                    &fill(
                        &words::review_different_row(EN),
                        &[("n", &dismissed.to_string())],
                    ),
                    Handler::Open(DIFFERENT.to_owned()),
                )
                .chevron()
                .into_block(),
            );
        }
        Ok(content)
    }
}

fn pair_card(b: &mut Build<'_>, pair: &Pair) -> wire::RoomBlock {
    let hand = &pair.hand;
    let statement = &pair.statement;
    let id = format!("{}/{}", hand.hand_id, statement.statement_id);
    let entered = fill(
        &words::review_entered(EN),
        &[
            (
                "day",
                &crate::kit::civil::short_in_line(EN, &hand.hand_day, &b.door.today()),
            ),
            ("account", &pair.account),
        ],
    );
    let hand_row = blocks::still_row(
        &mut b.sel,
        &format!("review/hand/{id}"),
        &money::payee(&hand.hand_title),
    )
    .meta(&entered)
    .amount(
        &money::fmt_minor(hand.amount_minor, &hand.currency),
        wire::RoomTone::Neutral,
    )
    .into_block();
    let stated = fill(
        &words::review_statement(EN),
        &[(
            "day",
            &crate::kit::civil::short_in_line(EN, &statement.statement_day, &b.door.today()),
        )],
    );
    let statement_row = blocks::still_row(
        &mut b.sel,
        &format!("review/statement/{id}"),
        &money::payee(&statement.statement_title),
    )
    .meta(&stated)
    .amount(
        &money::fmt_minor(statement.statement_amount_minor, &hand.currency),
        wire::RoomTone::Neutral,
    )
    .into_block();
    let verbs = blocks::action_pills(vec![
        wire::RoomAction {
            primary: true,
            ..blocks::action(
                &mut b.sel,
                &format!("review/same/{id}"),
                &words::review_same(EN),
                "",
                Handler::Tag(format!("review:same:{id}")),
            )
        },
        blocks::action(
            &mut b.sel,
            &format!("review/different/{id}"),
            &words::review_different(EN),
            "",
            Handler::Tag(format!("review:different:{id}")),
        ),
    ]);
    blocks::section(&mut b.sel, &format!("section/pair/{id}"), "")
        .style(wire::RoomSectionStyle::Card)
        .blocks(vec![hand_row, statement_row, verbs])
        .into_block()
}

impl RoomScreen for ReviewRoom {
    fn key(&self) -> String {
        REVIEW.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.asking.is_some() {
            let sheet = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &words::review_same_title(EN),
                    body: &words::review_same_body(EN),
                    warning: "",
                    confirm_label: &words::review_same(EN),
                    confirm: Handler::Tag("review:confirm".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Tag("review:keep".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, REVIEW)
                .title(&words::review_same_title(EN))
                .ready(vec![sheet])
                .build();
        }
        match self.content(b) {
            Ok(content) => room(wire::RoomKind::PushedPage, REVIEW)
                .title(&words::review_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(content)
                .build(),
            Err(_) => failed(
                b,
                wire::RoomKind::PushedPage,
                REVIEW,
                &words::review_title(EN),
                &words::title(EN),
            ),
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
            return Outcome::default();
        }
        let (command, sentence, hand, statement) = if let Some((hand, statement)) = tag
            .strip_prefix("review:same:")
            .and_then(|rest| rest.split_once('/'))
        {
            self.asking = Some((hand.to_owned(), statement.to_owned()));
            return Outcome::default();
        } else if let Some((hand, statement)) = tag
            .strip_prefix("review:different:")
            .and_then(|rest| rest.split_once('/'))
        {
            (
                "txn.dismiss_match",
                words::match_dismissed(EN),
                hand.to_owned(),
                statement.to_owned(),
            )
        } else if tag == "review:keep" {
            self.asking = None;
            return Outcome::default();
        } else if tag == "review:confirm"
            && let Some((hand, statement)) = self.asking.take()
        {
            (
                "txn.confirm_match",
                words::match_confirmed(EN),
                hand,
                statement,
            )
        } else {
            return Outcome::default();
        };
        let action = Act::new(command, json!({"hand_id": hand, "statement_id": statement}));
        match e.door.act(&action) {
            Ok(done) => Outcome::done(&sentence, done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

/// The pairs the member said are different payments, each one reversible.
struct DifferentRoom;

impl RoomScreen for DifferentRoom {
    fn key(&self) -> String {
        DIFFERENT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let back = words::review_title(EN);
        let pairs = match money::read_all_app_pages(b, &reads::MATCH_DISMISSALS) {
            Ok(rows) => rows,
            Err(_) => {
                return failed(
                    b,
                    wire::RoomKind::PushedPage,
                    DIFFERENT,
                    &words::dismissals_title(EN),
                    &back,
                );
            }
        };
        let content = if pairs.is_empty() {
            vec![blocks::empty(
                blocks::glyph("Link", "app.money"),
                &words::dismissals_empty_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = pairs
                .iter()
                .map(|pair| {
                    let id = format!("{}/{}", pair.hand_id, pair.statement_id);
                    let meta = format!(
                        "{} · {} · {}",
                        crate::kit::civil::short(EN, &pair.hand_day, &b.door.today()),
                        crate::kit::civil::short(EN, &pair.statement_day, &b.door.today()),
                        money::fmt_minor(pair.amount_minor, &pair.currency)
                    );
                    blocks::still_row(
                        &mut b.sel,
                        &format!("different/{id}"),
                        &format!(
                            "{} ≠ {}",
                            money::payee(&pair.hand_title),
                            money::payee(&pair.statement_title)
                        ),
                    )
                    .meta(&meta)
                    .trailing_key(
                        &mut b.sel,
                        &format!("different/{id}/back"),
                        &words::dismissals_put_back(EN),
                        Handler::Tag(format!("different:back:{id}")),
                    )
                    .into_block()
                })
                .collect();
            vec![
                blocks::section(&mut b.sel, "section/different", "")
                    .blocks(rows)
                    .into_block(),
            ]
        };
        room(wire::RoomKind::PushedPage, DIFFERENT)
            .title(&words::dismissals_title(EN))
            .back(&mut b.sel, &back)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        let Some((hand, statement)) = tag
            .strip_prefix("different:back:")
            .and_then(|rest| rest.split_once('/'))
        else {
            return Outcome::default();
        };
        let action = Act::new(
            "txn.reconsider_match",
            json!({"hand_id": hand, "statement_id": statement}),
        );
        match e.door.act(&action) {
            Ok(done) => Outcome::done(&words::dismissals_returned(EN), done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
