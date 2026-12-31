use super::super::blocks;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::mint_uuid_v7;
use super::super::screen::{Build, Event, Input, Nav, Outcome};
use super::super::selector::{Act, Handler};
use super::*;

/// Where the money goes. `swaps` renames the amount boxes when a swap puts other digits in them,
/// because a phone keeps what was typed under the name it was typed in.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Move {
    to_account_id: String,
    to_currency: String,
    arrives: TypedMoney,
    swaps: usize,
    #[serde(skip)]
    balances: BTreeMap<String, i64>,
}

impl Move {
    pub(super) fn named(&self, name: &str) -> String {
        if self.swaps == 0 {
            name.to_owned()
        } else {
            format!("{name}/{}", self.swaps)
        }
    }

    fn balance(
        &mut self,
        b: &mut Build<'_>,
        account: &reads::AccountSummary,
    ) -> Result<i64, String> {
        if let Some(held) = self.balances.get(&account.id) {
            return Ok(*held);
        }
        let balance = balance_of(b, account)?;
        self.balances.insert(account.id.clone(), balance);
        Ok(balance)
    }
}

pub(super) fn field_of(tag: &str) -> &str {
    if tag.starts_with("amount/") {
        "amount"
    } else {
        tag
    }
}

impl TxnForm {
    pub(super) fn directions(&self) -> Vec<wire::RoomOption> {
        let transfer = self.transfer.is_some();
        let mut options = vec![
            blocks::option(
                "expense",
                &words::direction_expense(EN),
                !self.is_income && !transfer,
            ),
            blocks::option("income", &words::direction_income(EN), self.is_income),
        ];
        if self.editing_id.is_none() {
            options.push(blocks::option(
                "transfer",
                &words::direction_transfer(EN),
                transfer,
            ));
        }
        options
    }

    pub(super) fn take_account(&mut self, id: &str) {
        match &mut self.transfer {
            Some(held) if !self.account_id.is_empty() => id.clone_into(&mut held.to_account_id),
            _ => id.clone_into(&mut self.account_id),
        }
    }

    fn arriving(&self) -> Option<i64> {
        let held = self.transfer.as_ref()?;
        if held.to_currency == self.currency {
            Some(self.amount_minor)
        } else {
            held.arrives.minor(&held.to_currency)
        }
    }

    fn transfer_ready(&self) -> bool {
        self.transfer.as_ref().is_some_and(|held| {
            !held.to_account_id.is_empty() && held.to_account_id != self.account_id
        }) && !self.account_id.is_empty()
            && self.edit.valid()
            && self.amount_minor > 0
            && self.arriving().is_some_and(|minor| minor > 0)
    }

    fn standing(
        held: &mut Move,
        b: &mut Build<'_>,
        account: Option<&reads::AccountSummary>,
        change: Option<i64>,
        day: &str,
    ) -> Result<String, String> {
        let Some(account) = account else {
            return Ok(String::new());
        };
        let now = held.balance(b, account)?;
        let counts = account.opening_on.as_deref().is_none_or(|open| day > open);
        let after = change
            .filter(|change| *change != 0 && counts)
            .and_then(|change| now.checked_add(change));
        let shown = fmt_minor(now, &account.currency);
        Ok(match after {
            Some(after) => fill(
                &words::transfer_then(EN),
                &[
                    ("now", &shown),
                    ("after", &fmt_minor(after, &account.currency)),
                ],
            ),
            None => shown,
        })
    }

    pub(super) fn transfer_page(
        &mut self,
        b: &mut Build<'_>,
        accounts: &[reads::AccountSummary],
        mut fields: Vec<wire::RoomField>,
    ) -> wire::Room {
        let mut held = self.transfer.take().unwrap_or_default();
        if held.to_account_id == self.account_id
            || !accounts.iter().any(|a| a.id == held.to_account_id)
        {
            held.to_account_id = match accounts {
                [one, other] if one.id == self.account_id => other.id.clone(),
                [other, one] if one.id == self.account_id => other.id.clone(),
                _ => String::new(),
            };
        }
        let from = accounts.iter().find(|a| a.id == self.account_id);
        let to = accounts.iter().find(|a| a.id == held.to_account_id);
        held.to_currency = to.map_or_else(|| self.currency.clone(), |to| to.currency.clone());
        let two = held.to_currency != self.currency;
        let day = self
            .fields
            .get_or("date", &b.door.today())
            .value()
            .to_owned();
        let sent = self.edit.valid().then_some(self.amount_minor);
        let arrives = if two {
            held.arrives.minor(&held.to_currency)
        } else {
            sent
        };
        let standing = Self::standing(&mut held, b, from, sent.map(i64::wrapping_neg), &day)
            .and_then(|from| Self::standing(&mut held, b, to, arrives, &day).map(|to| (from, to)));
        let (from_note, to_note) = match standing {
            Ok(notes) => notes,
            Err(why) => {
                self.transfer = Some(held);
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&self.page_title())
                    .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut from_field = form::choice(
            &mut b.sel,
            "from",
            &words::transfer_from(EN),
            wire::RoomChoiceStyle::Menu,
            or_choose(
                accounts
                    .iter()
                    .map(|a| blocks::option(&a.id, &a.title, a.id == self.account_id))
                    .collect(),
            ),
        )
        .hint(&from_note)
        .build();
        from_field.starts_group = true;
        fields.push(from_field);
        if accounts.len() > 1 {
            let swap = blocks::action(
                &mut b.sel,
                "field/swap",
                &words::transfer_swap(EN),
                "",
                Handler::Tag("swap".to_owned()),
            );
            let mut to_field = form::choice(
                &mut b.sel,
                "to",
                &words::transfer_to(EN),
                wire::RoomChoiceStyle::Menu,
                or_choose(
                    accounts
                        .iter()
                        .filter(|a| a.id != self.account_id)
                        .map(|a| blocks::option(&a.id, &a.title, a.id == held.to_account_id))
                        .collect(),
                ),
            )
            .hint(&to_note);
            if to.is_some() {
                to_field = to_field.accessory(swap);
            }
            fields.push(to_field.build());
        }
        if two {
            fields.push(
                held.arrives
                    .field(
                        &mut b.sel,
                        &held.named("arrives"),
                        &words::transfer_arrives(EN),
                        &held.to_currency,
                    )
                    .required()
                    .build(),
            );
        }
        let mut date = form::moment(
            &mut b.sel,
            b.door,
            "date",
            &words::field_date(EN),
            form::When::Day(&day),
        );
        if let Some(error) = &self.date_error {
            date = date.error(error);
        }
        let mut date = date.build();
        date.starts_group = true;
        fields.push(date);
        fields.push(
            form::text(
                &mut b.sel,
                &mut self.fields,
                "memo",
                &words::field_memo(EN),
                wire::RoomTextKind::Line,
                "",
                MAX_TEXT,
            )
            .hint(&words::field_memo_hint(EN))
            .build(),
        );
        fields.extend(self.repeat_field(&mut b.sel));
        self.transfer = Some(held);
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.transfer_ready(),
                dirty: self.has_changes(),
                drafted: self.drafted,
            },
        ));
        let mut content = Vec::new();
        if accounts.len() < 2 {
            let rows = vec![menu_row(
                &mut b.sel,
                "field/add_account",
                &words::add_account_row(EN),
                &words::transfer_second_account(EN),
                "Card",
                Handler::Tag("add_account".to_owned()),
            )];
            content.extend(menu_section(b, rows));
        }
        content.push(form::ready_to_type(
            form::stacked(form::form(fields, Vec::new(), save)),
            true,
        ));
        content.push(blocks::footnote(&words::transfer_note(EN)));
        room(wire::RoomKind::Editor, &self.key())
            .title(&self.page_title())
            .ready(content)
            .build()
    }

    pub(super) fn on_transfer(
        &mut self,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        let held = self.transfer.as_mut()?;
        match (tag, input) {
            ("from", Input::Option(id)) => {
                if *id == held.to_account_id {
                    held.to_account_id.clone_from(&self.account_id);
                }
                self.account_id.clone_from(id);
            }
            ("to", Input::Option(id)) => held.to_account_id.clone_from(id),
            ("swap", _) => {
                std::mem::swap(&mut self.account_id, &mut held.to_account_id);
                if held.to_currency != self.currency {
                    let arrived = held.arrives.minor(&held.to_currency);
                    held.arrives = if self.amount_minor == 0 {
                        TypedMoney::default()
                    } else {
                        TypedMoney::of(self.amount_minor, &self.currency)
                    };
                    self.amount_minor = arrived.and_then(i64::checked_abs).unwrap_or_default();
                    self.edit = AmountEdit::default();
                    std::mem::swap(&mut self.currency, &mut held.to_currency);
                    held.swaps += 1;
                }
            }
            (tag, _) if tag.split('/').next() == Some("arrives") => {
                held.arrives.take(input, &held.to_currency);
            }
            _ => return None,
        }
        self.dirty = true;
        self.persist_draft(e.door);
        Some(Outcome::default())
    }

    pub(super) fn save_transfer(&mut self, e: &mut Event<'_>) -> Outcome {
        if !self.transfer_ready() {
            return Outcome::default();
        }
        let Some(held) = &self.transfer else {
            return Outcome::default();
        };
        let mut input = json!({
            "id": mint_uuid_v7(e.door.now_ms()),
            "other_id": mint_uuid_v7(e.door.now_ms()),
            "account_id": self.account_id,
            "to_account_id": held.to_account_id,
            "posted_on": self.fields.get_or("date", "").value().trim(),
            "amount": money_input::decimal(self.amount_minor, &self.currency),
        });
        if held.to_currency != self.currency
            && let Some(arrives) = held.arrives.minor(&held.to_currency)
        {
            input["to_amount"] = json!(money_input::decimal(arrives, &held.to_currency));
        }
        let memo = self.fields.get_or("memo", "").value().trim();
        if !memo.is_empty() {
            input["memo"] = json!(memo);
        }
        let to = held.to_account_id.clone();
        let written = Act::new("transaction.transfer", input);
        if self.plan.is_some() {
            let mut payment = json!({
                "title": words::direction_transfer(EN),
                "amount": written.input["amount"],
                "flow": "out",
            });
            for name in ["to_amount", "memo"] {
                if let Some(value) = written.input.get(name) {
                    payment[name] = value.clone();
                }
            }
            return self.save_repeating(e, written, Some(&to), &payment);
        }
        match e.door.act(&written) {
            Ok(done) => {
                save_last_used_account(e.door, &self.account_id);
                self.clear_draft(e.door);
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&words::transfer_saved(EN), done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
