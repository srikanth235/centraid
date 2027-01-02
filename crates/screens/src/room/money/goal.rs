use centraid_domain::apps::money::goals::{
    ENTRIES, Entry, GOAL_BY_ID, GOALS, Goal, HELD, SET_ASIDE,
};

use super::super::blocks;
use super::super::door::Refused;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::mint_uuid_v7;
use super::super::money_metrics::{Plans, plans_swap, plans_switch};
use super::super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::entry::{about_minor, up_minor};
use super::*;
use crate::kit::civil;

pub(in super::super) const GOALS_PAGE: &str = "money/goals";
const NEW_GOAL: &str = "money/goals/new";
const DRAFT: &str = "goal";

pub(super) fn resolve(key: &str) -> Option<Box<dyn RoomScreen>> {
    if key == GOALS_PAGE {
        return Some(Box::new(GoalsRoom));
    }
    if key == NEW_GOAL {
        return Some(Box::<GoalForm>::default());
    }
    let rest = key.strip_prefix("money/goal/")?;
    let (id, verb) = rest.split_once('/').unwrap_or((rest, ""));
    let id = id.to_owned();
    Some(match verb {
        "" => Box::new(GoalRoom { id, loaded: 0 }),
        "edit" => Box::new(GoalForm {
            editing: Some(id),
            ..GoalForm::default()
        }),
        "add" => Box::new(EntrySheet::of(id, false)),
        "take" => Box::new(EntrySheet::of(id, true)),
        _ => return None,
    })
}

fn along(goal: &Goal) -> u32 {
    let done = i128::from(goal.saved_minor.max(0)) * 10_000 / i128::from(goal.target_minor.max(1));
    u32::try_from(done.min(10_000)).unwrap_or(10_000)
}

/// What a month has to bring to be there in time, or what the member has been adding.
fn pace(goal: &Goal, today: &str) -> String {
    let left = goal.still_to_go_minor();
    if left == 0 {
        return words::goal_reached(EN);
    }
    let left = fmt_minor(left, &goal.currency);
    let Some(by) = &goal.by_day else {
        return match goal.adding_minor(today) {
            Some(minor) => fill(
                &words::goal_no_date_adding(EN),
                &[("amount", &about_minor(minor, &goal.currency))],
            ),
            None => fill(&words::goal_no_date(EN), &[("left", &left)]),
        };
    };
    let day = civil::calendar_date(EN, by, today);
    if by.as_str() < today {
        return fill(&words::goal_late(EN), &[("left", &left), ("day", &day)]);
    }
    if by.get(..7) == today.get(..7) {
        return fill(
            &words::goal_this_month(EN),
            &[("left", &left), ("day", &day)],
        );
    }
    goal.monthly_needed_minor(today).map_or_else(
        || words::not_available(EN),
        |minor| {
            fill(
                &words::goal_monthly(EN),
                &[("amount", &up_minor(minor, &goal.currency)), ("day", &day)],
            )
        },
    )
}

fn free_words(held: i64, balance: i64, currency: &str) -> (String, wire::RoomTone) {
    balance.checked_sub(held).map_or_else(
        || (words::not_available(EN), wire::RoomTone::Neutral),
        |free| {
            if free < 0 {
                let over = fmt_minor(free.saturating_neg(), currency);
                (
                    fill(&words::aside_over(EN), &[("amount", &over)]),
                    wire::RoomTone::Warning,
                )
            } else {
                (
                    fill(
                        &words::aside_free(EN),
                        &[("amount", &fmt_minor(free, currency))],
                    ),
                    wire::RoomTone::Neutral,
                )
            }
        },
    )
}

pub(super) fn aside_row(
    b: &mut Build<'_>,
    account: &str,
    balance: i64,
    currency: &str,
) -> Result<Option<wire::RoomBlock>, Refused> {
    let held = b
        .run(&HELD, &Args::new().text("account", account))?
        .rows
        .into_iter()
        .next()
        .flatten();
    let Some(held) = held else {
        return Ok(None);
    };
    let (free, tone) = free_words(held, balance, currency);
    let row = blocks::row(
        &mut b.sel,
        "goals/aside",
        &words::aside_title(EN),
        Handler::Open(GOALS_PAGE.to_owned()),
    )
    .meta(&free)
    .meta_tone(tone)
    .amount(&fmt_minor(held, currency), wire::RoomTone::Neutral)
    .into_block();
    Ok(Some(
        blocks::section(&mut b.sel, "section/aside", "")
            .block(row)
            .into_block(),
    ))
}

struct GoalsRoom;

impl GoalsRoom {
    fn content(b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused> {
        let today = b.door.today();
        let goals = read_all_app_pages(b, &GOALS)?;
        let mut content = vec![plans_switch(&mut b.sel, Plans::Goals)];
        if goals.is_empty() {
            content.push(blocks::empty(
                blocks::glyph("Flag", "app.money"),
                &words::goals_empty(EN),
                None,
            ));
            return Ok(content);
        }
        let rows: Vec<wire::RoomBlock> = goals
            .iter()
            .map(|goal| {
                blocks::row(
                    &mut b.sel,
                    &format!("goal/{}", goal.id),
                    &goal.title,
                    Handler::Open(format!("money/goal/{}", goal.id)),
                )
                .meta(&pace(goal, &today))
                .amount(
                    &fmt_minor(goal.saved_minor, &goal.currency),
                    wire::RoomTone::Neutral,
                )
                .plan(
                    &fill(
                        &words::goal_of(EN),
                        &[("target", &fmt_minor(goal.target_minor, &goal.currency))],
                    ),
                    along(goal),
                )
                .into_block()
            })
            .collect();
        content.push(
            blocks::section(&mut b.sel, "section/goals", "")
                .blocks(rows)
                .into_block(),
        );
        let held = read_all_app_pages(b, &SET_ASIDE)?;
        let rows: Vec<wire::RoomBlock> = held
            .iter()
            .map(|held| {
                let (free, tone) = free_words(held.held_minor, held.balance_minor, &held.currency);
                blocks::row(
                    &mut b.sel,
                    &format!("aside/{}", held.account_id),
                    &held.title,
                    Handler::Open(format!("money/account/{}", held.account_id)),
                )
                .meta(&free)
                .meta_tone(tone)
                .amount(
                    &fmt_minor(held.held_minor, &held.currency),
                    wire::RoomTone::Neutral,
                )
                .into_block()
            })
            .collect();
        content.push(
            blocks::section(&mut b.sel, "section/aside", &words::aside_title(EN))
                .blocks(rows)
                .into_block(),
        );
        content.push(blocks::footnote(&words::aside_note(EN)));
        Ok(content)
    }
}

impl RoomScreen for GoalsRoom {
    fn key(&self) -> String {
        GOALS_PAGE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = Self::content(b);
        let page = room(wire::RoomKind::PushedPage, GOALS_PAGE)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN));
        match content {
            Ok(content) => page
                .key(
                    &mut b.sel,
                    "key/add",
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &words::goal_new(EN),
                    Handler::Open(NEW_GOAL.to_owned()),
                )
                .ready(content),
            Err(refused) => page.failed(&mut b.sel, &refused.0, &shared::kit_retry(EN)),
        }
        .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        plans_swap(tag, input, Plans::Goals).unwrap_or_default()
    }
}

fn goal_of(b: &mut Build<'_>, id: &str) -> Result<Goal, String> {
    b.run(&GOAL_BY_ID, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| words::goal_gone(EN))
}

struct GoalRoom {
    id: String,
    loaded: usize,
}

impl GoalRoom {
    fn entry(b: &mut Build<'_>, entry: &Entry, currency: &str, today: &str) -> wire::RoomBlock {
        let said = if entry.amount_minor < 0 {
            words::goal_taken(EN)
        } else {
            words::goal_added(EN)
        };
        let (amount, tone) = flow_look(entry.amount_minor, currency);
        blocks::still_row(
            &mut b.sel,
            &format!("entry/{}", entry.entry_id),
            &civil::short(EN, &entry.day, today),
        )
        .meta(&said)
        .amount(&amount, tone)
        .into_block()
    }

    fn content(&self, b: &mut Build<'_>, goal: &Goal) -> Result<Vec<wire::RoomBlock>, String> {
        let today = b.door.today();
        let money = |minor| fmt_minor(minor, &goal.currency);
        let saved = money(goal.saved_minor);
        let of = fill(
            &words::goal_of(EN),
            &[("target", &money(goal.target_minor))],
        );
        let account = b
            .run(
                &reads::ACCOUNT_BY_ID,
                &Args::new().text("id", &goal.parent_id),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .map(|account| account.title)
            .unwrap_or_default();
        let mut facts = vec![blocks::fact(
            &words::goal_left(EN),
            &money(goal.still_to_go_minor()),
            wire::RoomFactKind::Money,
        )];
        if let Some(by) = &goal.by_day {
            facts.push(blocks::fact(
                &words::goal_by(EN),
                &civil::calendar_date(EN, by, &today),
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(monthly) = goal.monthly_minor {
            facts.push(blocks::fact(
                &words::goal_each_month(EN),
                &money(monthly),
                wire::RoomFactKind::Money,
            ));
        }
        facts.push(blocks::fact(
            &words::goal_kept_in(EN),
            &account,
            wire::RoomFactKind::Text,
        ));
        let mut keys = vec![wire::RoomAction {
            primary: true,
            ..blocks::action(
                &mut b.sel,
                "goal/add",
                &words::goal_add(EN),
                "",
                Handler::Open(format!("money/goal/{}/add", goal.id)),
            )
        }];
        if goal.saved_minor > 0 {
            keys.push(blocks::action(
                &mut b.sel,
                "goal/take",
                &words::goal_take(EN),
                "",
                Handler::Open(format!("money/goal/{}/take", goal.id)),
            ));
        }
        let mut content = vec![
            blocks::figure_block(wire::RoomFigure {
                label: words::goal_saved(EN),
                value: format!("{saved} {of}"),
                value_parts: vec![
                    blocks::figure_part(&saved, false),
                    blocks::figure_part(&of, true),
                ],
                caption: pace(goal, &today),
                plan_bp: Some(along(goal)),
                ..wire::RoomFigure::default()
            }),
            blocks::action_pills(keys),
            blocks::inline_facts(facts),
        ];
        let entries = b
            .reload(&ENTRIES, &Args::new().text("id", &goal.id), self.loaded)
            .map_err(|refused| refused.0)?;
        let more = entries.next.is_some();
        let mut rows: Vec<wire::RoomBlock> = entries
            .rows
            .iter()
            .map(|entry| Self::entry(b, entry, &goal.currency, &today))
            .collect();
        if goal.starting_minor > 0 && !more {
            rows.push(
                blocks::still_row(&mut b.sel, "entry/start", &words::goal_started(EN))
                    .amount(&money(goal.starting_minor), wire::RoomTone::Neutral)
                    .into_block(),
            );
        }
        if !rows.is_empty() {
            let mut section =
                blocks::section(&mut b.sel, "section/entries", &words::goal_entries(EN))
                    .blocks(rows);
            if more {
                section = section.next_page(&mut b.sel, "section/entries/next");
            }
            content.push(section.into_block());
        }
        content.push(blocks::footnote(&words::aside_note(EN)));
        Ok(content)
    }
}

impl RoomScreen for GoalRoom {
    fn key(&self) -> String {
        format!("money/goal/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let found = goal_of(b, &self.id)
            .and_then(|goal| self.content(b, &goal).map(|content| (goal, content)));
        let (goal, content) = match found {
            Ok(found) => found,
            Err(why) => {
                return room(wire::RoomKind::PushedPage, &key)
                    .title(&words::plans_goals(EN))
                    .back(&mut b.sel, &words::more_plans(EN))
                    .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                    .build();
            }
        };
        let menu = ItemMenu::new(&mut b.sel, "menu", &goal.id)
            .own(
                "edit",
                &words::goal_edit(EN),
                "Pencil",
                Handler::Open(format!("{key}/edit")),
            )
            .widget()
            .trash(item_menu::to_trash(&goal.id, true))
            .build();
        room(wire::RoomKind::PushedPage, &key)
            .title(&goal.title)
            .back(&mut b.sel, &words::more_plans(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "section/entries/next" {
            self.loaded = self.loaded.max(50) + 50;
        }
        Outcome::default()
    }
}

struct EntrySheet {
    id: String,
    takes: bool,
    goal: Option<Goal>,
    amount: TypedMoney,
    day: String,
    dirty: bool,
}

impl EntrySheet {
    fn of(id: String, takes: bool) -> Self {
        Self {
            id,
            takes,
            goal: None,
            amount: TypedMoney::default(),
            day: String::new(),
            dirty: false,
        }
    }

    fn minor(&self) -> Option<i64> {
        self.amount
            .minor(&self.goal.as_ref()?.currency)
            .filter(|minor| *minor > 0)
    }

    fn too_much(&self) -> Option<String> {
        let goal = self.goal.as_ref().filter(|_| self.takes)?;
        (self.minor()? > goal.saved_minor).then(|| {
            fill(
                &words::goal_take_limit(EN),
                &[("amount", &fmt_minor(goal.saved_minor, &goal.currency))],
            )
        })
    }
}

impl RoomScreen for EntrySheet {
    fn key(&self) -> String {
        let verb = if self.takes { "take" } else { "add" };
        format!("money/goal/{}/{verb}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = if self.takes {
            words::goal_take(EN)
        } else {
            words::goal_add(EN)
        };
        if self.goal.is_none() {
            match goal_of(b, &self.id) {
                Ok(goal) => {
                    if let Some(monthly) = goal.monthly_minor.filter(|_| !self.takes) {
                        self.amount = TypedMoney::of(monthly, &goal.currency);
                    }
                    self.day = b.door.today();
                    self.goal = Some(goal);
                }
                Err(why) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&title)
                        .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        let Some(goal) = self.goal.clone() else {
            return room(wire::RoomKind::Sheet, &self.key()).build();
        };
        let too_much = self.too_much();
        let mut amount = self
            .amount
            .field(
                &mut b.sel,
                "amount",
                &words::field_amount(EN),
                &goal.currency,
            )
            .required();
        if let Some(why) = &too_much {
            amount = amount.error(why);
        }
        let day = form::moment(
            &mut b.sel,
            b.door,
            "day",
            &words::field_date(EN),
            form::When::Day(&self.day),
        );
        let save = Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: self.minor().is_some() && too_much.is_none(),
                dirty: self.dirty,
                drafted: false,
            },
        ));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![
                blocks::quiet(&goal.title),
                form::ready_to_type(
                    form::form(vec![amount.build(), day.build()], Vec::new(), save),
                    true,
                ),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "amount" => {
                if let Some(goal) = &self.goal {
                    self.amount.take(input, &goal.currency);
                    self.dirty = true;
                }
                Outcome::default()
            }
            "day" => {
                if let Input::Moment(day) = input {
                    self.day.clone_from(day);
                    self.dirty = true;
                }
                Outcome::default()
            }
            "save" => {
                let (Some(minor), Some(goal), None) = (self.minor(), &self.goal, self.too_much())
                else {
                    return Outcome::default();
                };
                let (minor, said) = if self.takes {
                    (-minor, words::goal_took(EN))
                } else {
                    (minor, words::goal_put(EN))
                };
                let act = Act::new(
                    "goal.record",
                    json!({
                        "id": self.id,
                        "entry_id": mint_uuid_v7(e.door.now_ms()),
                        "expected_rev": goal.edit_version,
                        "day": self.day,
                        "amount": money_input::magnitude(minor, &goal.currency),
                        "flow": money_input::flow(minor),
                    }),
                );
                match e.door.act(&act) {
                    Ok(done) => Outcome {
                        nav: Nav::Pop,
                        ..Outcome::done(
                            &fill(
                                &said,
                                &[("amount", &fmt_minor(minor.abs(), &goal.currency))],
                            ),
                            done.undo,
                        )
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Typed {
    title: String,
    parent_id: String,
    target: TypedMoney,
    by_day: String,
    starting: TypedMoney,
    monthly: TypedMoney,
}

#[derive(Default)]
struct GoalForm {
    editing: Option<String>,
    goal: Option<Goal>,
    typed: Typed,
    was: Typed,
    fields: Fields,
    accounts: Vec<reads::AccountSummary>,
    loaded: bool,
    drafted: bool,
}

impl GoalForm {
    fn title(&self) -> String {
        if self.editing.is_some() {
            words::goal_edit(EN)
        } else {
            words::goal_new(EN)
        }
    }

    fn currency(&self) -> &str {
        self.accounts
            .iter()
            .find(|account| account.id == self.typed.parent_id)
            .or(self.accounts.first())
            .map_or("", |account| account.currency.as_str())
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        self.accounts = read_all_app_pages(b, &reads::ACCOUNTS).map_err(|refused| refused.0)?;
        self.accounts.retain(|account| !owes(&account.account_type));
        if let Some(id) = &self.editing {
            let goal = match &self.goal {
                Some(goal) => goal.clone(),
                None => goal_of(b, id)?,
            };
            if !self
                .accounts
                .iter()
                .any(|account| account.id == goal.parent_id)
            {
                self.accounts.extend(
                    b.run(
                        &reads::ACCOUNT_BY_ID,
                        &Args::new().text("id", &goal.parent_id),
                    )
                    .map_err(|refused| refused.0)?
                    .rows,
                );
            }
            self.accounts
                .retain(|account| account.currency == goal.currency);
            if !self.loaded {
                let money = |minor| TypedMoney::of(minor, &goal.currency);
                self.typed = Typed {
                    title: goal.title.clone(),
                    parent_id: goal.parent_id.clone(),
                    target: money(goal.target_minor),
                    by_day: goal.by_day.clone().unwrap_or_default(),
                    starting: money(goal.starting_minor),
                    monthly: goal.monthly_minor.map(money).unwrap_or_default(),
                };
            }
            self.goal = Some(goal);
        } else if !self.loaded
            && let Some(key) = draft_key_for(b.door, DRAFT)
            && let Some(raw) = b.door.device_get(&key)
            && let Ok(value) = serde_json::from_str::<Value>(&raw)
            && value.get("v").and_then(Value::as_i64) == Some(1)
            && let Some(typed) = value
                .get("fields")
                .and_then(|fields| fields.get("typed"))
                .and_then(|typed| serde_json::from_value(typed.clone()).ok())
        {
            self.typed = typed;
            self.drafted = true;
        }
        if self.editing.is_none()
            && !self
                .accounts
                .iter()
                .any(|account| account.id == self.typed.parent_id)
        {
            self.typed.parent_id = match &*self.accounts {
                [only] => only.id.clone(),
                several => last_used_account(b.door)
                    .filter(|last| several.iter().any(|account| account.id == *last))
                    .unwrap_or_default(),
            };
        }
        if !self.loaded {
            self.loaded = true;
            self.fields.set_str("title", &self.typed.title);
            self.was = if self.drafted {
                Typed::default()
            } else {
                self.typed.clone()
            };
        }
        Ok(())
    }

    fn plan(&self) -> Option<Goal> {
        let currency = self.currency();
        let title = self.typed.title.trim();
        let starting_minor = if self.typed.starting.empty() {
            0
        } else {
            self.typed.starting.minor(currency)?
        };
        let monthly_minor = if self.typed.monthly.empty() {
            None
        } else {
            Some(
                self.typed
                    .monthly
                    .minor(currency)
                    .filter(|minor| *minor > 0)?,
            )
        };
        let target_minor = self
            .typed
            .target
            .minor(currency)
            .filter(|minor| *minor > 0)?;
        let entries = self
            .goal
            .as_ref()
            .map_or(0, |goal| goal.saved_minor - goal.starting_minor);
        let kept = !self.typed.parent_id.is_empty();
        (!title.is_empty() && kept && starting_minor >= 0).then(|| Goal {
            id: self.editing.clone().unwrap_or_default(),
            title: title.to_owned(),
            parent_id: self.typed.parent_id.clone(),
            currency: currency.to_owned(),
            edit_version: self.goal.as_ref().map_or(0, |goal| goal.edit_version),
            target_minor,
            by_day: Some(self.typed.by_day.clone()).filter(|day| !day.is_empty()),
            starting_minor,
            monthly_minor,
            saved_minor: starting_minor.saturating_add(entries),
            first_day: None,
        })
    }

    fn needed(&self, today: &str) -> Option<String> {
        let goal = self.plan()?;
        let by = goal.by_day.as_deref().filter(|day| *day > today)?;
        if by.get(..7) == today.get(..7) || goal.still_to_go_minor() == 0 {
            return None;
        }
        let months = u64::try_from(goal.months_left(today)?).ok()?;
        Some(fill(
            &words::goal_in_time(EN, months),
            &[(
                "amount",
                &up_minor(goal.monthly_needed_minor(today)?, &goal.currency),
            )],
        ))
    }

    fn keep(&mut self, door: &dyn Door) {
        if self.editing.is_some() {
            return;
        }
        let Some(key) = draft_key_for(door, DRAFT) else {
            return;
        };
        let bare = Typed {
            parent_id: self.typed.parent_id.clone(),
            ..Typed::default()
        };
        if self.typed == bare {
            let _ = door.device_delete(&key);
            self.drafted = false;
            return;
        }
        let record = json!({
            "v": 1,
            "kind": DRAFT,
            "fields": { "route": NEW_GOAL, "title": self.typed.title, "typed": self.typed },
            "saved_at": door.now_ms(),
        });
        self.drafted = door.device_put(&key, &record.to_string()).is_ok();
    }

    fn drop_draft(&mut self, door: &dyn Door) {
        if self.editing.is_none()
            && let Some(key) = draft_key_for(door, DRAFT)
        {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }

    fn fields(&mut self, b: &mut Build<'_>, today: &str) -> Vec<wire::RoomField> {
        let currency = self.currency().to_owned();
        let title = form::text(
            &mut b.sel,
            &mut self.fields,
            "title",
            &words::repeat_field_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required()
        .build();
        let target = self
            .typed
            .target
            .field(&mut b.sel, "target", &words::goal_how_much(EN), &currency)
            .required()
            .build();
        let mut by = form::moment(
            &mut b.sel,
            b.door,
            "by",
            &words::goal_by(EN),
            form::When::Day(&self.typed.by_day),
        )
        .when_empty(&words::goal_any_day(EN))
        .suggest_moment(Some(b.door.shift_day(today, 180)))
        .removable();
        if !self.typed.by_day.is_empty() && self.typed.by_day.as_str() < today {
            by = by.error(&words::goal_by_past(EN));
        }
        let kept = form::choice(
            &mut b.sel,
            "account",
            &words::goal_kept_in(EN),
            wire::RoomChoiceStyle::Menu,
            or_choose(
                self.accounts
                    .iter()
                    .map(|account| {
                        blocks::option(
                            &account.id,
                            &account.title,
                            account.id == self.typed.parent_id,
                        )
                    })
                    .collect(),
            ),
        )
        .required()
        .build();
        let mut starting = self
            .typed
            .starting
            .field(
                &mut b.sel,
                "starting",
                &words::goal_start_with(EN),
                &currency,
            )
            .build();
        starting.starts_group = true;
        let monthly = self
            .typed
            .monthly
            .field(
                &mut b.sel,
                "monthly",
                &words::goal_monthly_field(EN),
                &currency,
            )
            .build();
        vec![title, target, by.build(), kept, starting, monthly]
    }
}

impl RoomScreen for GoalForm {
    fn key(&self) -> String {
        self.editing
            .as_ref()
            .map_or_else(|| NEW_GOAL.to_owned(), |id| format!("money/goal/{id}/edit"))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let title = self.title();
        if let Err(why) = self.load(b) {
            return room(wire::RoomKind::Editor, &key)
                .title(&title)
                .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                .build();
        }
        if self.accounts.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "goal/account",
                &words::add_account_row(EN),
                "",
                Handler::Open(NEW_ACCOUNT.to_owned()),
            );
            return room(wire::RoomKind::Editor, &key)
                .title(&title)
                .back(&mut b.sel, &words::more_plans(EN))
                .ready(vec![blocks::empty(
                    glyph("Flag", "app.money"),
                    &words::goal_needs_account(EN),
                    Some(add),
                )])
                .build();
        }
        let today = b.door.today();
        let fields = self.fields(b, &today);
        let past = !self.typed.by_day.is_empty() && self.typed.by_day < today;
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.plan().is_some() && !past,
                dirty: self.typed != self.was,
                drafted: self.drafted,
            },
        ));
        let mut content = vec![form::ready_to_type(
            form::stacked(form::form(fields, Vec::new(), save)),
            self.editing.is_none(),
        )];
        content.extend(self.needed(&today).map(|line| blocks::quiet(&line)));
        content.push(blocks::footnote(&words::goal_monthly_note(EN)));
        room(wire::RoomKind::Editor, &key)
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let currency = self.currency().to_owned();
        match (tag, input) {
            ("title", Input::Text(text)) => {
                self.fields.set_str("title", text);
                text.clone_into(&mut self.typed.title);
            }
            ("target", input) => self.typed.target.take(input, &currency),
            ("starting", input) => self.typed.starting.take(input, &currency),
            ("monthly", input) => self.typed.monthly.take(input, &currency),
            ("by", Input::Moment(day)) => self.typed.by_day.clone_from(day),
            ("account", Input::Option(id)) => self.typed.parent_id.clone_from(id),
            ("cancel", _) => {
                self.drop_draft(e.door);
                return Outcome::pop();
            }
            ("save", _) => return self.save(e),
            _ => return Outcome::default(),
        }
        self.keep(e.door);
        Outcome::default()
    }
}

impl GoalForm {
    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let Some(goal) = self.plan() else {
            return Outcome::default();
        };
        let id = self
            .editing
            .clone()
            .unwrap_or_else(|| mint_uuid_v7(e.door.now_ms()));
        let mut input = json!({
            "id": id,
            "title": goal.title,
            "parent_id": goal.parent_id,
            "currency": goal.currency,
            "target": money_input::decimal(goal.target_minor, &goal.currency),
            "by_day": goal.by_day,
            "starting": money_input::decimal(goal.starting_minor, &goal.currency),
        });
        if let Some(monthly) = goal.monthly_minor {
            input["monthly"] = json!(money_input::decimal(monthly, &goal.currency));
        }
        let act = if self.editing.is_some() {
            input["expected_rev"] = json!(goal.edit_version);
            Act::new("goal.edit", input)
        } else {
            Act::new("goal.add", input)
        };
        match e.door.act(&act) {
            Ok(done) => {
                self.drop_draft(e.door);
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(
                        &fill(&words::goal_saved_as(EN), &[("goal", &goal.title)]),
                        done.undo,
                    )
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
