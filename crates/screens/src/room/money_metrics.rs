use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::money as reads;
use centraid_domain::read::{Args, Read, Reader};
use centraid_vault::commands::txn::MATCH_DAYS;

use super::blocks::{self, Confirm};
use super::frame::room;
use super::money;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, fill, money as words, shared};
use serde_json::json;

pub const RECURRING: &str = "money/recurring";
pub const REVIEW: &str = "money/review";
pub const DIFFERENT: &str = "money/review/different";
const EN: Locale = Locale::En;

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(RECURRING, || Box::new(RecurringRoom))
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
                    blocks::still_row(
                        &mut b.sel,
                        &format!("recurring/{index}"),
                        &candidate.display_payee,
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
        content.insert(1, blocks::footnote(&words::recurring_basis(EN)));
        room(wire::RoomKind::PushedPage, RECURRING)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = plans_swap(tag, input, true) {
            return outcome;
        }
        if let Some(outcome) = money::handle_band_nav(tag) {
            return outcome;
        }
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
    let mut total = 0;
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
