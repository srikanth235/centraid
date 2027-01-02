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
    eval_expr, select_clause, select_cols, select_scalar, select_where,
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
            clarify_prob: None,
        })
    }

    fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.other.clone().map(|text| GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: Some(0.2),
            clarify_prob: None,
        }))
    }
}

#[derive(Default)]
struct Vault {
    hits: Vec<CeixHit>,
    trashed: Vec<CeixHit>,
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
        if let Some(SlotValue::Text(parent)) = query.filters.get("parent_id") {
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

    fn resolve_trashed_mention(&self, surface: &str, allowed_kinds: &[&str]) -> Vec<CeixHit> {
        self.trashed
            .iter()
            .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
            .filter(|h| h.title.eq_ignore_ascii_case(surface))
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
fn a_restore_nobody_asked_for_never_reaches_the_vault() {
    let mut vault = Vault::with(vec![hit("note", "live", "Passport")]);
    vault.trashed.push(hit("note", "n1", "Passport"));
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
    assert_eq!(slot(&vault, "id"), entity("n1"));
}

#[test]
fn an_unknown_shop_category_moves_into_the_title() {
    let add = "do(txn.add(title='Tea', amount=90, flow=out, category_id=ref('Blue Tokai')))";
    let vault = Vault::default();
    run(&vault, "spent 90 on tea at blue tokai", add);
    assert_eq!(slot(&vault, "title"), text("Tea at Blue Tokai"));
    assert_eq!(slot(&vault, "category_id"), None);

    let account = Vault::default();
    let out = run(
        &account,
        "spent 90 on tea from blue tokai",
        "do(txn.add(title='Tea', amount=90, flow=out, account_id=ref('Blue Tokai')))",
    );
    assert_eq!(out.status, "target_not_found");
}

#[test]
fn a_possessive_without_an_apostrophe_still_finds_the_person() {
    let vault = Vault::with(vec![
        hit("person", "p-meera", "Meera Iyer"),
        hit("person", "p-james", "James Cole"),
    ]);
    let people = |name: &str| select_where("*", "person", &format!("ref('{name}')"));
    let out = run(&vault, "when is meeras birthday", people("Meeras"));
    assert!(out.text.contains("Meera Iyer"), "{}", out.text);
    let out = run(&vault, "james number", people("James"));
    assert!(out.text.contains("James Cole"), "{}", out.text);
    assert!(!out.text.contains("Meera"), "{}", out.text);
}

#[test]
fn a_named_list_reads_what_is_open_under_it() {
    let mut vault = Vault::with(vec![
        hit("task_list", "l-home", "Chores"),
        hit("task", "t-shop", "Weekend shop"),
        hit("note", "n-pack", "Packing"),
    ]);
    vault.under.insert("l-home", vec!["Mop"]);
    vault.under.insert("t-shop", vec!["Eggs", "Rice"]);
    let lists = |name: &str| select_where("*", "task_list", &format!("ref('{name}')"));
    let count = |name: &str| select_where("count(*)", "task_list", &format!("ref('{name}')"));
    let assert_open_under = |id: &str| {
        let queries = vault.queries.lock().unwrap();
        let query = queries.last().unwrap();
        assert_eq!(query.kind, "task");
        assert_eq!(
            query.filters.get("parent_id"),
            Some(&SlotValue::Text(id.to_owned()))
        );
        assert_eq!(
            query.filters.get("status"),
            Some(&SlotValue::Enum("open".to_owned()))
        );
    };
    assert_eq!(
        run(&vault, "how many on chores", count("chores")).text,
        "1 open reminder in Chores"
    );
    assert_open_under("l-home");
    let out = run(&vault, "what is in weekend shop", lists("Weekend shop"));
    assert!(out.text.starts_with("Weekend shop\n\n"), "{}", out.text);
    assert!(out.text.contains("Eggs") && out.text.contains("Rice"));
    assert_open_under("t-shop");
    assert_eq!(
        run(&vault, "how much is left to pack", count("packing")).text,
        "2 unchecked items in Packing"
    );
    run(&vault, "show my lists", select_cols("*", "task_list"));
    assert_eq!(
        vault.queries.lock().unwrap().last().unwrap().kind,
        "task_list"
    );
}

#[test]
fn an_ordinal_reads_that_visible_item() {
    let vault = Vault::with(vec![
        hit("event", "e1", "Standup"),
        hit("event", "e2", "Dentist"),
    ]);
    let mut state = SessionState::default();
    let all = select_cols("*", "event");
    turn(&vault, sure(all.clone()), &mut state, "what is on");
    let first = select_clause("event", "*") + " ORDER BY starts ASC LIMIT 1";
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
    let both = select_where("*", "event", "during('tomorrow') AND during('next week')");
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
        sure(select_cols("*", "task")),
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
fn a_question_about_the_assistant_is_not_a_people_lookup() {
    let vault = Vault::with(vec![hit("person", "p1", "Meera Iyer")]);
    let out = run(&vault, "who are you", select_cols("*", "person"));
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
fn an_invented_item_name_after_an_ordinal_means_the_visible_one() {
    let vault = Vault::with(vec![
        hit("task", "t1", "Water the fig"),
        hit("task", "t2", "Call the vet"),
    ]);
    let mut state = SessionState::default();
    turn(
        &vault,
        sure(select_cols("*", "task")),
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
fn a_change_is_asked_for_in_more_ways_than_a_verb() {
    let vault = Vault::with(vec![
        hit("person", "p1", "Farah Khan"),
        hit("event", "e1", "Dentist"),
        hit("note", "n1", "Lease renewal"),
    ]);
    let out = run(
        &vault,
        "throw away the lease renewal note",
        "do(entity.trash(id=ref('Lease renewal')))",
    );
    assert_eq!(ops(&vault), ["entity.trash"], "{}", out.text);

    let coffee = "do(event.add(title='Coffee', starts=at('tomorrow')))";
    for said in [
        "my coffee with farah tomorrow",
        "coffee tomorrow",
        "is there coffee with farah tomorrow",
        "coffee with farah tomorrow?",
    ] {
        let vault = Vault::with(vec![hit("person", "p1", "Farah Khan")]);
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

#[test]
fn a_reminder_only_keeps_the_date_and_clock_the_member_said() {
    for (said, proposed, wanted) in [
        ("remind me to buy 9 pots", "tomorrow", None),
        ("remind me to buy 9 pots", "today 09:00", None),
        ("remind me to buy 9 pots", "yesterday 09:00", None),
        ("remind me to buy 9 pots", "this week", None),
        (
            "remind me to buy 9 pots tomorrow",
            "tomorrow 09:00",
            text("2026-12-24"),
        ),
        (
            "remind me to buy plants tomorrow",
            "tomorrow",
            text("2026-12-24"),
        ),
        (
            "remind me to buy plants tomorrow at 9",
            "tomorrow 09:00",
            text("2026-12-24T09:00"),
        ),
        (
            "remind me to buy plants tomorrow at 6pm",
            "tomorrow 18:00",
            text("2026-12-24T18:00"),
        ),
        (
            "remind me to buy plants tomorrow at 6pm",
            "tomorrow 06:00",
            text("2026-12-24"),
        ),
    ] {
        let vault = Vault::default();
        run(
            &vault,
            said,
            format!("do(task.add(title='Buy plants', due=at('{proposed}')))"),
        );
        assert_eq!(ops(&vault), ["task.add"], "{said}");
        assert_eq!(slot(&vault, "due"), wanted, "{said}");
    }
}

#[test]
fn a_raw_due_date_in_a_reminder_still_needs_a_source() {
    for (said, wanted) in [
        ("remind me to buy plants", None),
        ("remind me to buy plants on 2030-03-05", text("2030-03-05")),
    ] {
        let vault = Vault::default();
        run(
            &vault,
            said,
            "do(task.add(title='Buy plants', due='2030-03-05'))",
        );
        assert_eq!(ops(&vault), ["task.add"], "{said}");
        assert_eq!(slot(&vault, "due"), wanted, "{said}");
    }
}
