use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::check::CheckError;
use centraid_assist::exec::{ActCall, Handle, ReadPlan, SlotValue};
use centraid_assist::ground::CeixHit;
use centraid_assist::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError,
};
use centraid_assist::result::Card;
use centraid_assist::state::{EntityHandle, Proposal, SessionState, WorkingSet};
use centraid_assist::turn::{
    CommitOutcome, FREE_TIME, QueryResult, SavepointPreview, TurnEngine, TurnOutcome, VaultDoor,
};
use centraid_domain::chat_dialect::{
    eval_expr, select_clause, select_cols, select_scalar, select_where, subquery_ids,
};

struct Said {
    primary: String,
    prob: f32,
    other: Option<String>,
}

impl Model for Said {
    fn has_vision(&self) -> bool {
        false
    }

    fn has_adapter(&self) -> bool {
        true
    }

    fn generate(
        &self,
        req: &GenerateRequest,
        _on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        let text = if req.lora_mode == LoraMode::On {
            self.primary.clone()
        } else {
            "I cannot access your data.".to_owned()
        };
        Ok(GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: Some(self.prob),
        })
    }

    fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.other.clone().map(|text| GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: Some(0.2),
        }))
    }
}

#[derive(Default)]
struct Vault {
    hits: Vec<CeixHit>,
    done: Vec<&'static str>,
    under: BTreeMap<&'static str, Vec<&'static str>>,
    calls: Mutex<Vec<Vec<ActCall>>>,
    queries: Mutex<Vec<ReadPlan>>,
}

fn hit(kind: &str, id: &str, title: &str) -> CeixHit {
    CeixHit {
        kind: kind.to_owned(),
        entity_id: id.to_owned(),
        title: title.to_owned(),
        exact: false,
        line: None,
    }
}

fn inside(kind: &str, id: &str, title: &str, line: &str) -> CeixHit {
    CeixHit {
        line: Some(line.to_owned()),
        ..hit(kind, id, title)
    }
}

impl Vault {
    fn with(hits: Vec<CeixHit>) -> Self {
        Self {
            hits,
            ..Self::default()
        }
    }

    fn rows(&self, query: &ReadPlan) -> Vec<(String, String, String)> {
        let row = |h: &CeixHit| (h.kind.clone(), h.entity_id.clone(), h.title.clone());
        if let Some(SlotValue::Text(parent)) = query.filters.get("parent") {
            return self
                .under
                .get(parent.as_str())
                .into_iter()
                .flatten()
                .map(|title| ("task".to_owned(), (*title).to_owned(), (*title).to_owned()))
                .collect();
        }
        let ids: Vec<String> = match query.filters.get("id") {
            Some(SlotValue::Text(id)) => vec![id.clone()],
            Some(SlotValue::HandleList(list)) => list.iter().map(Handle::as_str).collect(),
            _ => {
                return self
                    .hits
                    .iter()
                    .filter(|h| h.kind == query.kind)
                    .map(row)
                    .collect();
            }
        };
        let open = query.filters.contains_key("status");
        ids.iter()
            .filter(|id| !open || !self.done.contains(&id.as_str()))
            .filter_map(|id| self.hits.iter().find(|h| h.entity_id == *id).map(row))
            .collect()
    }
}

impl VaultDoor for Vault {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, CheckError> {
        self.calls.lock().unwrap().push(calls.to_vec());
        let lines: Vec<String> = calls.iter().map(|c| c.op.clone()).collect();
        Ok(SavepointPreview {
            proposal: Proposal {
                id: "p".to_owned(),
                op: calls[0].op.clone(),
                calls: calls.to_vec(),
                ready: true,
                destructive: false,
                fields: Vec::new(),
                missing_slots: Vec::new(),
                editor_route: None,
                summary_lines: lines.clone(),
                pre_images: BTreeMap::new(),
            },
            summary_lines: lines,
        })
    }

    fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
        unreachable!("nothing is confirmed here")
    }

    fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
        self.queries.lock().unwrap().push(query.clone());
        let rows = self.rows(query);
        let cards: Vec<Card> = rows
            .iter()
            .map(|(kind, id, title)| {
                let open = query.marks_free_time && self.done.contains(&id.as_str());
                Card::new("vault", kind, id, title).qualifier(if open { FREE_TIME } else { "" })
            })
            .collect();
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: query.kind.clone(),
                predicate: String::new(),
                sort: String::new(),
                total_count: cards.len() as u64,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards,
            has_more: false,
            summary: None,
            next_page_count: None,
        })
    }

    fn resolve_mention(
        &self,
        surface: &str,
        allowed_kinds: &[&str],
        _state: &SessionState,
    ) -> Vec<CeixHit> {
        let needles: Vec<String> = surface.split_whitespace().map(str::to_lowercase).collect();
        self.hits
            .iter()
            .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
            .filter(|h| {
                let text =
                    format!("{} {}", h.title, h.line.as_deref().unwrap_or_default()).to_lowercase();
                text.split_whitespace()
                    .any(|word| needles.iter().any(|n| word.starts_with(n.as_str())))
            })
            .cloned()
            .collect()
    }

    fn note_body(&self, id: &str) -> Option<String> {
        (id == "n-pack").then(|| "- [ ] socks\n- [x] charger\n- [ ] adaptor".to_owned())
    }

    fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        Some("2026-12-23T10:00:00Z".to_owned())
    }
}

struct Turn {
    text: String,
    chips: Vec<String>,
    status: String,
}

fn turn(vault: &Vault, model: Said, state: &mut SessionState, said: &str) -> Turn {
    let outcome = TurnEngine::compiled()
        .run_turn(
            &model,
            vault,
            state,
            said,
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let status = state
        .last_trace
        .as_ref()
        .and_then(|t| t.guard_status.clone())
        .unwrap_or_default();
    match outcome {
        TurnOutcome::Answered { text, chips, .. } => Turn {
            text,
            chips: chips.into_iter().map(|c| c.label).collect(),
            status,
        },
        TurnOutcome::Refused { reason, detail } => Turn {
            text: format!("{reason}: {detail}"),
            chips: Vec::new(),
            status,
        },
    }
}

fn sure(primary: impl Into<String>) -> Said {
    Said {
        primary: primary.into(),
        prob: 1.0,
        other: None,
    }
}

fn unsure(primary: impl Into<String>, prob: f32, other: impl Into<String>) -> Said {
    Said {
        primary: primary.into(),
        prob,
        other: Some(other.into()),
    }
}

fn run(vault: &Vault, said: &str, primary: impl Into<String>) -> Turn {
    turn(vault, sure(primary), &mut SessionState::default(), said)
}

fn ops(vault: &Vault) -> Vec<String> {
    vault
        .calls
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .map(|c| c.op.clone())
        .collect()
}

fn slot(vault: &Vault, name: &str) -> Option<SlotValue> {
    vault
        .calls
        .lock()
        .unwrap()
        .last()?
        .first()?
        .slots
        .get(name)
        .cloned()
}

fn entity(id: &str) -> Option<SlotValue> {
    Some(SlotValue::Handle(Handle::Entity(id.to_owned())))
}

fn text(value: &str) -> Option<SlotValue> {
    Some(SlotValue::Text(value.to_owned()))
}

#[test]
fn a_cancelled_reminder_is_trashed_and_only_a_reminder_is_looked_for() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Water the fig"),
        hit("note", "n1", "Water the fig"),
    ]);
    run(
        &vault,
        "scrap the fig reminder",
        "do(task.cancel(id=ref('fig')))",
    );
    assert_eq!(ops(&vault), ["entity.trash"]);
    assert_eq!(slot(&vault, "id"), entity("t1"));
}

#[test]
fn readings_that_agree_after_normalising_go_to_the_preview() {
    let all = subquery_ids("tasks", None);
    let vault = Vault::default();
    let cancel = format!("task.cancel(id={all})");
    let out = turn(
        &vault,
        unsure(
            format!("do(entity.trash(id={all}))"),
            0.5,
            format!("do({cancel}, {cancel})"),
        ),
        &mut SessionState::default(),
        "delete every single task",
    );
    assert_eq!(out.text, "entity.trash");
    assert!(out.chips.is_empty());
}

#[test]
fn a_choice_never_shows_an_internal_word() {
    let vault = Vault::with(vec![hit("task", "t1", "Call the plumber")]);
    let out = turn(
        &vault,
        unsure(
            "do(entity.trash(id=ref('plumber')))",
            0.5,
            "do(task.complete(id=ref('plumber')))",
        ),
        &mut SessionState::default(),
        "clear plumber",
    );
    assert_eq!(out.chips, ["plumber (Move to Trash)", "plumber (Reminder)"]);
    assert!(!out.text.contains("entity"), "{}", out.text);
}

#[test]
fn something_done_completes_the_one_open_reminder_it_names() {
    let restore = "do(entity.restore(id=ref('passport')))";
    let mut vault = Vault::with(vec![
        hit("task", "t-old", "Renew passport photos"),
        hit("task", "t-pass", "Renew passport"),
    ]);
    vault.done = vec!["t-old"];
    let out = run(&vault, "i renewed my passport", restore);
    assert_eq!(out.text, "task.complete");
    assert_eq!(slot(&vault, "id"), entity("t-pass"));

    let tied = Vault::with(vec![
        hit("task", "t-a", "Pay water bill"),
        hit("task", "t-b", "Pay phone bill"),
    ]);
    let out = run(
        &tied,
        "ive paid the bill",
        "do(transaction.add(title='Bill', amount=1))",
    );
    assert_eq!(out.chips, ["Pay water bill", "Pay phone bill"]);
    assert!(out.text.starts_with("Which"), "{}", out.text);
    assert!(ops(&tied).is_empty());

    let none = Vault::default();
    let out = run(&none, "i renewed my passport", restore);
    assert_eq!(
        out.text,
        "I couldn't find an open reminder for that, so nothing changed."
    );
    assert!(ops(&none).is_empty());
}

#[test]
fn a_restore_nobody_asked_for_never_reaches_the_vault() {
    let vault = Vault::with(vec![hit("note", "n1", "Passport")]);
    let out = run(
        &vault,
        "passport please",
        "do(entity.restore(id=ref('passport')))",
    );
    assert!(out.text.contains("restore"), "{}", out.text);
    assert!(ops(&vault).is_empty());

    run(
        &vault,
        "restore my passport note",
        "do(entity.restore(id=ref('passport')))",
    );
    assert_eq!(ops(&vault), ["entity.restore"]);
}

#[test]
fn an_unknown_shop_category_moves_into_the_title() {
    let add = "do(transaction.add(title='Tea', amount=90, category_id=ref('Blue Tokai')))";
    let vault = Vault::default();
    run(&vault, "spent 90 on tea at blue tokai", add);
    assert_eq!(slot(&vault, "title"), text("Tea at Blue Tokai"));
    assert_eq!(slot(&vault, "category_id"), None);

    let account = Vault::default();
    let out = run(
        &account,
        "spent 90 on tea from blue tokai",
        "do(transaction.add(title='Tea', amount=90, account_id=ref('Blue Tokai')))",
    );
    assert_eq!(out.status, "target_not_found");
}

#[test]
fn a_possessive_without_an_apostrophe_still_finds_the_person() {
    let vault = Vault::with(vec![
        hit("person", "p-meera", "Meera Iyer"),
        hit("person", "p-james", "James Cole"),
    ]);
    let people = |name: &str| select_where("*", "people", &format!("ref('{name}')"));
    let out = run(&vault, "when is meeras birthday", people("Meeras"));
    assert!(out.text.contains("Meera Iyer"), "{}", out.text);
    let out = run(&vault, "james number", people("James"));
    assert!(out.text.contains("James Cole"), "{}", out.text);
    assert!(!out.text.contains("Meera"), "{}", out.text);
}

#[test]
fn a_named_list_reads_what_is_open_under_it() {
    let mut vault = Vault::with(vec![
        hit("list", "l-home", "Chores"),
        hit("task", "t-shop", "Weekend shop"),
        hit("note", "n-pack", "Packing"),
    ]);
    vault.under.insert("l-home", vec!["Mop"]);
    vault.under.insert("t-shop", vec!["Eggs", "Rice"]);
    let lists = |name: &str| select_where("*", "lists", &format!("ref('{name}')"));
    let count = |name: &str| select_where("count(*)", "lists", &format!("ref('{name}')"));
    assert_eq!(
        run(&vault, "how many on chores", count("chores")).text,
        "1 open reminder in Chores"
    );
    let out = run(&vault, "what is in weekend shop", lists("Weekend shop"));
    assert!(out.text.starts_with("Weekend shop\n\n"), "{}", out.text);
    assert!(out.text.contains("Eggs") && out.text.contains("Rice"));
    assert_eq!(
        run(&vault, "how much is left to pack", count("packing")).text,
        "2 unchecked items in Packing"
    );
    run(&vault, "show my lists", select_cols("*", "lists"));
    assert_eq!(vault.queries.lock().unwrap().last().unwrap().kind, "list");
}

#[test]
fn an_ordinal_reads_that_visible_item() {
    let vault = Vault::with(vec![
        hit("event", "e1", "Standup"),
        hit("event", "e2", "Dentist"),
    ]);
    let mut state = SessionState::default();
    let all = select_cols("*", "events");
    turn(&vault, sure(all.clone()), &mut state, "what is on");
    let first = select_clause("events", "*") + " ORDER BY start ASC LIMIT 1";
    let out = turn(
        &vault,
        sure(first.clone()),
        &mut state,
        "where is the second one",
    );
    assert!(out.text.contains("Dentist"), "{}", out.text);
    assert!(!out.text.contains("Standup"), "{}", out.text);
    let out = turn(&vault, sure(first), &mut state, "and the ninth one");
    assert!(out.text.contains("Standup"), "{}", out.text);
}

#[test]
fn a_follow_up_keeps_the_date_that_was_said() {
    let vault = Vault::default();
    let both = select_where("*", "events", "during('tomorrow') AND during('next week')");
    let out = run(&vault, "and next week?", both.clone());
    assert!(
        out.text.starts_with("Next week, 28 Dec – 3 Jan\n"),
        "{}",
        out.text
    );
    let out = run(&vault, "tomorrow and next week", both);
    assert!(out.text.contains("don't fit together"), "{}", out.text);
}

#[test]
fn an_unsure_read_of_the_wrong_kind_reads_the_named_one() {
    let vault = Vault::with(vec![hit("note", "n1", "Offsite ideas")]);
    let weights = select_scalar("sum(value) FROM daily_figures");
    let out = turn(
        &vault,
        unsure(weights.clone(), 0.3, weights.clone()),
        &mut SessionState::default(),
        "can you sum up the note offsite ideas",
    );
    assert!(out.text.contains("Offsite ideas"), "{}", out.text);
    assert_eq!(vault.queries.lock().unwrap().last().unwrap().kind, "note");

    let clarified = turn(
        &vault,
        unsure(weights.clone(), 0.3, weights),
        &mut SessionState::default(),
        "add up the numbers",
    );
    assert!(clarified.text.contains("clarify"), "{}", clarified.text);
    assert_eq!(vault.queries.lock().unwrap().last().unwrap().kind, "note");
}

#[test]
fn asking_for_your_own_item_searches_before_chatting() {
    let vault = Vault::with(vec![hit("document", "d1", "Visa letter")]);
    let out = run(&vault, "where is my visa letter", "CHAT()");
    assert!(out.text.contains("Visa letter"), "{}", out.text);
    let out = run(&vault, "how do visas work", "CHAT()");
    assert_eq!(out.text, "I cannot access your data.");
}

/// Repeats the search of the question before it, until it is asked without it.
#[derive(Default)]
struct Repeats {
    asked: Mutex<Vec<String>>,
}

impl Model for Repeats {
    fn has_vision(&self) -> bool {
        false
    }

    fn has_adapter(&self) -> bool {
        true
    }

    fn generate(
        &self,
        req: &GenerateRequest,
        _on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        let old = select_where("*", "vault", "about('spare keys')");
        let text = if req.dynamic_prompt.contains("about('spare keys')") {
            old
        } else {
            select_where("*", "vault", "about('parking')")
        };
        self.asked.lock().unwrap().push(text.clone());
        Ok(GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: Some(1.0),
        })
    }
}

#[test]
fn a_new_question_is_never_answered_with_the_search_before_it() {
    let vault = Vault::with(vec![inside("note", "n1", "Lease", "parking is bay 4")]);
    let ask = |said: &str| {
        let model = Repeats::default();
        let mut state = SessionState {
            prev_stmt: Some(select_where("*", "vault", "about('spare keys')")),
            ..SessionState::default()
        };
        let outcome = TurnEngine::compiled()
            .run_turn(
                &model,
                &vault,
                &mut state,
                said,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        let TurnOutcome::Answered { text, .. } = outcome else {
            panic!("expected an answer");
        };
        (text, model.asked.into_inner().unwrap().len())
    };
    let (text, asked) = ask("what does my lease say about parking");
    assert!(text.contains("parking is bay 4"), "{text}");
    assert_eq!(asked, 2);
    assert_eq!(ask("only the notes about that").1, 1);
}

#[test]
fn a_match_inside_an_item_is_quoted_and_never_written_to() {
    let body = inside("note", "n-house", "House", "spare keys are with Noor");
    let search = select_where("*", "vault", "about('spare keys')");
    let out = run(
        &Vault::with(vec![body.clone(), hit("task", "t1", "Cut spare keys")]),
        "where are the spare keys",
        search.clone(),
    );
    assert_eq!(
        out.text,
        "Spare keys\n\n1 task: Cut spare keys\nHouse: spare keys are with Noor"
    );
    let only = run(
        &Vault::with(vec![body.clone()]),
        "where are the spare keys",
        search,
    );
    assert_eq!(only.text, "Spare keys\n\nHouse: spare keys are with Noor");

    let vault = Vault::with(vec![body]);
    let out = run(
        &vault,
        "delete the keys note",
        "do(entity.trash(id=ref('keys')))",
    );
    assert_eq!(out.status, "target_not_found");
    assert!(ops(&vault).is_empty());
}

#[test]
fn a_stored_secret_is_sent_to_locker_and_not_repeated() {
    let vault = Vault::default();
    let out = run(&vault, "make a note with my bank pin 4821", "CHAT()");
    assert_eq!(out.chips, ["Add to Locker"]);
    assert!(!out.text.contains("4821"));
}

#[test]
fn an_ordinal_in_a_write_binds_the_visible_item() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Water the fig"),
        hit("task", "t2", "Call the vet"),
    ]);
    let mut state = SessionState::default();
    turn(
        &vault,
        sure(select_cols("*", "tasks")),
        &mut state,
        "my reminders",
    );
    let trash = "do(entity.trash(id=ref('second')))";
    turn(&vault, sure(trash), &mut state, "delete the second one");
    assert_eq!(slot(&vault, "id"), entity("t2"));

    let out = turn(
        &vault,
        sure("do(entity.trash(id=ref('ninth')))"),
        &mut state,
        "delete the ninth one",
    );
    assert_eq!(out.text, "There are only 2 items in that list.");
}

#[test]
fn what_an_account_holds_is_never_answered_by_adding_up_spending() {
    let vault = Vault::with(vec![
        hit("account", "a1", "Juniper Savings"),
        hit("account", "a2", "Wallet"),
    ]);
    let sum = select_scalar("sum(amount) FROM transactions");
    let kinds = |said: &str| {
        run(&vault, said, sum.clone());
        let queries = vault.queries.lock().unwrap();
        queries.last().unwrap().kind.clone()
    };
    assert_eq!(kinds("how much money is in juniper savings"), "account");
    assert_eq!(
        vault
            .queries
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .filters
            .get("id"),
        Some(&SlotValue::HandleList(vec![Handle::Entity(
            "a1".to_owned()
        )]))
    );
    assert_eq!(kinds("whats my balance"), "account");
    assert_eq!(kinds("how much is left in my food budget"), "transaction");
    assert_eq!(kinds("how much did i spend"), "transaction");
}

#[test]
fn a_catch_up_with_nobody_completes_the_open_reminder() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Call the dentist"),
        hit("person", "p1", "Meera Iyer"),
    ]);
    let log = |who: &str| format!("do(touch.log(people=ref('{who}'), kind=call))");
    let out = run(&vault, "I called the dentist", log("Dentist"));
    assert_eq!(out.text, "task.complete");
    let out = run(&vault, "I called Meera", log("Meera"));
    assert_eq!(out.text, "touch.log");
    let out = run(&vault, "I called Zed", log("Zed"));
    assert_eq!(out.status, "target_not_found");
}

#[test]
fn a_question_about_the_assistant_is_not_a_people_lookup() {
    let vault = Vault::with(vec![hit("person", "p1", "Meera Iyer")]);
    let out = run(&vault, "who are you", select_cols("*", "people"));
    assert!(!out.text.contains("Meera"), "{}", out.text);
    assert!(vault.queries.lock().unwrap().is_empty());
}

#[test]
fn a_computed_date_is_written_out_without_the_inner_syntax() {
    let vault = Vault::default();
    let out = run(
        &vault,
        "what day is christmas",
        eval_expr("weekday(date('christmas'))"),
    );
    assert_eq!(out.text, "25 December 2026 is a Friday.");
    let out = run(&vault, "what is 15% of 2400", eval_expr("15% * 2400"));
    assert_eq!(out.text, "15% × 2,400\n\n360");
    let out = run(
        &vault,
        "date 10 days from now",
        eval_expr("date('today') + 10 days"),
    );
    assert_eq!(out.text, "Saturday 2 January 2027");
}

#[test]
fn a_said_minute_on_the_calendar_reads_that_minute_only() {
    let vault = Vault::default();
    let at = select_where("*", "events", "during('tomorrow 19:30')");
    run(&vault, "anything at 9:30 tomorrow", at);
    let day = select_where("*", "events", "during('tomorrow')");
    let start = || {
        let mut queries = vault.queries.lock().unwrap();
        let start = queries.iter().find_map(|q| q.filters.get("start").cloned());
        queries.clear();
        start.unwrap()
    };
    assert_eq!(start(), SlotValue::Text("2026-12-24T09:30".to_owned()));
    run(&vault, "anything tomorrow", day);
    assert_eq!(start(), SlotValue::Text("2026-12-24".to_owned()));
}

#[test]
fn an_invented_item_name_after_an_ordinal_means_the_visible_one() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Water the fig"),
        hit("task", "t2", "Call the vet"),
    ]);
    let mut state = SessionState::default();
    turn(
        &vault,
        sure(select_cols("*", "tasks")),
        &mut state,
        "my reminders",
    );
    let trash = "do(entity.trash(id=ref('Task 2')))";
    turn(&vault, sure(trash), &mut state, "delete the second one");
    assert_eq!(slot(&vault, "id"), entity("t2"));
    let named = "do(entity.trash(id=ref('fig')))";
    turn(&vault, sure(named), &mut state, "delete the second fig");
    assert_eq!(slot(&vault, "id"), entity("t1"));
}

#[test]
fn an_event_that_takes_no_time_is_named_without_making_the_member_busy() {
    let mut vault = Vault::with(vec![hit("event", "e1", "Rent due")]);
    vault.done = vec!["e1"];
    let asked = "am i free tomorrow at 3pm";
    let statement = || select_scalar("free_at('tomorrow 15:00')");
    let free = run(&vault, asked, statement());
    assert!(
        free.text
            .ends_with("Yes, you're free then. Also that day: Rent due."),
        "{}",
        free.text
    );

    vault.hits.push(hit("event", "e2", "Dentist"));
    let busy = run(&vault, asked, statement());
    assert!(
        busy.text.contains("No, you're busy then: Dentist"),
        "{}",
        busy.text
    );
    assert!(!busy.text.contains("Rent due"), "{}", busy.text);
}

#[test]
fn a_birthday_is_read_from_the_person_and_not_made_up() {
    let vault = Vault::with(vec![hit("person", "p1", "Dana Fox")]);
    let made_up = run(&vault, "when is danas birthday", eval_expr("date('day 3')"));
    assert!(made_up.text.contains("Dana Fox"), "{}", made_up.text);

    let said = run(&vault, "what date is the 3rd", eval_expr("date('day 3')"));
    assert!(said.text.contains("3 January 2027"), "{}", said.text);
}

#[test]
fn asking_when_something_is_looks_for_that_thing() {
    let vault = Vault::with(vec![
        hit("event", "e1", "Rent due"),
        hit("task", "t1", "Buy rice"),
    ]);
    let everything = || select_where("*", "tasks", "status = 'open'");
    let rent = run(&vault, "when is rent due", everything());
    assert!(rent.text.contains("Rent due"), "{}", rent.text);
    assert!(!rent.text.contains("Buy rice"), "{}", rent.text);

    let next = run(&vault, "when is my next reminder due", everything());
    assert!(next.text.contains("Buy rice"), "{}", next.text);
}

#[test]
fn readings_that_differ_only_by_extras_nobody_said_go_to_the_preview() {
    let vault = Vault::default();
    let plain = "do(task.add(title='Email Farah', due=at('this week')))";
    let extra = "do(task.add(title='Email Farah', due=at('this weekend'), location_name='Farah'))";
    let mut state = SessionState::default();
    turn(
        &vault,
        unsure(plain, 0.53, extra),
        &mut state,
        "remind me to email Farah this evening at 6:45",
    );
    assert_eq!(ops(&vault), ["task.add"]);

    let other = Vault::default();
    let elsewhere = "do(task.add(title='Call Farah', due=at('this weekend')))";
    turn(
        &other,
        unsure(plain, 0.53, elsewhere),
        &mut SessionState::default(),
        "remind me to email Farah this evening at 6:45",
    );
    assert!(ops(&other).is_empty());
}

#[test]
fn something_done_is_ticked_off_whatever_was_written_for_it() {
    let vault = || {
        Vault::with(vec![
            hit("task", "t1", "Pick up dry cleaning"),
            hit("task", "t2", "Book dentist appointment"),
        ])
    };
    for (said, written) in [
        (
            "I picked up the dry cleaning",
            "do(workout.log(starts=at('today'), title='Pick up the dry cleaning'))",
        ),
        (
            "I've booked the dentist appointment",
            "do(event.propose(title='Dentist appointment', starts=at('today')))",
        ),
        (
            "picked up the dry cleaning just now",
            "do(transaction.add(title='Dry cleaning', amount=1))",
        ),
    ] {
        let vault = vault();
        run(&vault, said, written);
        assert_eq!(ops(&vault), ["task.complete"], "{said}");
    }

    for (said, written, op) in [
        (
            "I booked a table at Lume for friday",
            "do(event.propose(title='Table at Lume', starts=at('friday')))",
            "event.propose",
        ),
        (
            "I booked the dentist appointment for friday at 3pm",
            "do(event.propose(title='Dentist appointment', starts=at('friday 15:00')))",
            "event.propose",
        ),
    ] {
        let vault = vault();
        run(&vault, said, written);
        assert_eq!(ops(&vault), [op], "{said}");
    }
}

#[test]
fn deleting_the_last_one_trashes_the_visible_item_even_when_a_read_was_written() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Buy rice"),
        hit("task", "t2", "Send the lease"),
    ]);
    let mut state = SessionState::default();
    let list = select_where("*", "tasks", "status = 'open'");
    turn(&vault, sure(list.clone()), &mut state, "show my reminders");
    turn(
        &vault,
        sure(list.clone()),
        &mut state,
        "delete the last one",
    );
    assert_eq!(ops(&vault), ["entity.trash"]);
    assert_eq!(slot(&vault, "id"), entity("t2"));

    let shown = Vault::with(vec![hit("task", "t1", "Buy rice")]);
    turn(&shown, sure(list.clone()), &mut state, "show my reminders");
    turn(&shown, sure(list), &mut state, "open the last one");
    assert!(ops(&shown).is_empty());
}

#[test]
fn a_change_is_asked_for_in_more_ways_than_a_verb() {
    let vault = || {
        Vault::with(vec![
            hit("person", "p1", "Farah Khan"),
            hit("event", "e1", "Dentist"),
            hit("note", "n1", "Lease renewal"),
        ])
    };
    let coffee = "do(event.propose(title='Coffee', starts=at('tomorrow')))";
    for (said, written, op) in [
        ("coffee with farah tomorrow", coffee, "event.propose"),
        ("coffee tomorrow at 11am", coffee, "event.propose"),
        (
            "saw farah yesterday",
            "do(touch.log(people=ref('Farah Khan'), kind=in_person, starts=at('yesterday')))",
            "touch.log",
        ),
        (
            "bring the dentist forward to 9am tomorrow",
            "do(event.edit(id=ref('Dentist'), starts=at('tomorrow')))",
            "event.edit",
        ),
        (
            "throw away the lease renewal note",
            "do(entity.trash(id=ref('Lease renewal')))",
            "entity.trash",
        ),
    ] {
        let vault = vault();
        let out = run(&vault, said, written);
        assert_eq!(ops(&vault), [op], "{said}: {}", out.text);
    }
    for said in [
        "my coffee with farah tomorrow",
        "coffee tomorrow",
        "is there coffee with farah tomorrow",
        "coffee with farah tomorrow?",
    ] {
        let vault = vault();
        run(&vault, said, coffee);
        assert!(ops(&vault).is_empty(), "{said}");
    }
}

#[test]
fn a_date_that_was_said_survives_being_written_out_in_full() {
    let vault = Vault::default();
    run(
        &vault,
        "remind me to pay rent on the 1st at 10am",
        "do(task.add(title='Pay rent', due=at('day 1')))",
    );
    assert_eq!(ops(&vault), ["task.add"]);

    let vault = Vault::default();
    run(
        &vault,
        "remind me to pay rent",
        "do(task.add(title='Pay rent', due=at('march 9')))",
    );
    assert!(ops(&vault).is_empty());
}
