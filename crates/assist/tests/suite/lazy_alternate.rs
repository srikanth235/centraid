use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use centraid_assist::exec::{ActCall, ReadPlan};
use centraid_assist::ground::CeixHit;
use centraid_assist::model::{CancelFlag, GenerateOutput, GenerateRequest, Model, ModelError};
use centraid_assist::result::Card;
use centraid_assist::state::{EntityHandle, Proposal, SessionState, WorkingSet};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnEvent, TurnOutcome, VaultDoor,
};
use centraid_domain::chat_dialect::select_scalar;

type Log = Arc<Mutex<Vec<String>>>;

enum Other {
    Says(String),
    Fails,
    Cancels,
}

struct CountingModel {
    primary: String,
    prob: f32,
    other: Other,
    alternates: AtomicUsize,
    log: Log,
}

fn output(text: &str, prob: f32) -> GenerateOutput {
    GenerateOutput {
        text: text.to_owned(),
        decision_prob: Some(prob),
        tokens_generated: 4,
    }
}

impl Model for CountingModel {
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        if request.gbnf_grammar.is_none() {
            return Ok(output("Hello.", 0.9));
        }
        for piece in self.primary.as_bytes().chunks(3) {
            on_token(std::str::from_utf8(piece).unwrap());
        }
        self.log.lock().unwrap().push("generated".to_owned());
        Ok(output(&self.primary, self.prob))
    }

    fn alternate(&self, request: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        self.alternates.fetch_add(1, Ordering::SeqCst);
        self.log.lock().unwrap().push("alternate".to_owned());
        match &self.other {
            Other::Says(text) => Ok(Some(output(text, 0.3))),
            Other::Fails => Err(ModelError::Engine("no second choice".to_owned())),
            Other::Cancels => {
                request.cancel.cancel();
                Err(ModelError::Cancelled)
            }
        }
    }

    fn has_vision(&self) -> bool {
        false
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

struct Door;

impl VaultDoor for Door {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, centraid_assist::check::CheckError> {
        Ok(SavepointPreview {
            proposal: Proposal {
                id: "preview".to_owned(),
                op: calls[0].op.clone(),
                calls: calls.to_vec(),
                ready: true,
                destructive: false,
                fields: Vec::new(),
                missing_slots: Vec::new(),
                editor_route: None,
                summary_lines: vec!["Ready.".to_owned()],
                pre_images: Default::default(),
            },
            summary_lines: vec!["Ready.".to_owned()],
        })
    }

    fn commit_pending(&self, _proposal: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
        Err("unused".to_owned())
    }

    fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: query.kind.clone(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![Card::new("reminders", "task", "task-1", "Water plants")],
            has_more: false,
            summary: None,
            next_page_count: None,
        })
    }

    fn resolve_mention(
        &self,
        _surface: &str,
        _allowed_kinds: &[&str],
        _state: &SessionState,
    ) -> Vec<CeixHit> {
        vec![CeixHit {
            kind: "document".to_owned(),
            entity_id: "doc-1".to_owned(),
            title: "Passport".to_owned(),
            exact: true,
            line: None,
        }]
    }

    fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        Some("2026-12-17T10:00:00Z".to_owned())
    }
}

struct Ran {
    outcome: Result<TurnOutcome, ModelError>,
    events: Vec<TurnEvent>,
    alternates: usize,
    log: Vec<String>,
    state: SessionState,
}

fn run(said: &str, primary: &str, prob: f32, other: Other) -> Ran {
    let log: Log = Arc::default();
    let model = CountingModel {
        primary: primary.to_owned(),
        prob,
        other,
        alternates: AtomicUsize::new(0),
        log: Arc::clone(&log),
    };
    let mut state = SessionState::default();
    let mut events = Vec::new();
    let outcome = TurnEngine::compiled().run_turn(
        &model,
        &Door,
        &mut state,
        said,
        &[],
        None,
        "UTC",
        CancelFlag::new(),
        &mut |event| {
            let name = match &event {
                TurnEvent::Planned { .. } => "planned",
                TurnEvent::Activity { .. } => "activity",
                TurnEvent::Cards(_) => "cards",
                TurnEvent::Token(_) => "token",
                TurnEvent::Pending(_) => "pending",
            };
            log.lock().unwrap().push(name.to_owned());
            events.push(event);
        },
    );
    let log = log.lock().unwrap().clone();
    Ran {
        outcome,
        events,
        alternates: model.alternates.load(Ordering::SeqCst),
        log,
        state,
    }
}

const OPEN_TASKS: &str = "* FROM tasks WHERE status = 'open'";
const ALL_TASKS: &str = "* FROM tasks";
const DUE_TODAY: &str = "* FROM tasks WHERE status = 'open' AND during('today')";
const ADD_TASK: &str = "do(task.add(title='Stretch', due=at('today 07:00')))";
const TRASH: &str = "do(entity.trash(id=ref('Passport')))";

#[test]
fn an_unused_alternate_is_never_computed() {
    let cases: [(&str, &str, f32); 8] = [
        ("what is open", &select_scalar(OPEN_TASKS), 0.6),
        ("work out 5 plus 100 for me", "EVAL 5 + 100", 0.4),
        ("mumble", "not a statement", 0.1),
        ("hello there", "CHAT()", 0.7),
        ("add stretch at 7", ADD_TASK, 0.7),
        ("trash my passport", TRASH, 0.82),
        ("never mind", "CANCEL()", 0.2),
        ("more", "MORE()", 0.2),
    ];
    for (said, primary, prob) in cases {
        let ran = run(said, primary, prob, Other::Says(select_scalar(ALL_TASKS)));
        assert!(ran.outcome.is_ok(), "{primary}");
        assert_eq!(ran.alternates, 0, "{primary} at {prob}");
        assert_eq!(ran.state.last_trace.unwrap().raw_alternate_ir, None);
    }
}

#[test]
fn each_path_that_needs_the_alternate_computes_it_once() {
    let cases: [(&str, &str, f32); 5] = [
        ("hello there", "CHAT()", 0.5),
        ("add stretch at 7", ADD_TASK, 0.6),
        ("trash my passport", TRASH, 0.75),
        ("show 7 reminders", &select_scalar(ALL_TASKS), 0.4),
        ("what is open", &select_scalar(OPEN_TASKS), 0.4),
    ];
    for (said, primary, prob) in cases {
        let ran = run(said, primary, prob, Other::Says(select_scalar(ALL_TASKS)));
        assert!(ran.outcome.is_ok(), "{primary}");
        assert_eq!(ran.alternates, 1, "{primary} at {prob}");
        assert_eq!(
            ran.state.last_trace.unwrap().raw_alternate_ir.as_deref(),
            Some(select_scalar(ALL_TASKS).as_str())
        );
    }
}

#[test]
fn a_low_margin_read_answers_before_the_alternate() {
    let ran = run(
        "what is open",
        &select_scalar(OPEN_TASKS),
        0.4,
        Other::Says(select_scalar(DUE_TODAY)),
    );
    assert_eq!(
        ran.log,
        [
            "planned",
            "generated",
            "activity",
            "cards",
            "token",
            "alternate"
        ]
    );
    let Ok(TurnOutcome::Answered { text, chips, .. }) = ran.outcome else {
        panic!("answered")
    };
    let tokens: Vec<&String> = ran
        .events
        .iter()
        .filter_map(|e| match e {
            TurnEvent::Token(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, [&text]);
    assert!(chips.iter().any(|c| c.id == "alt_read"));
    assert!(
        ran.state
            .proposal_choices
            .iter()
            .any(|c| c.id == "alt_read")
    );
}

#[test]
fn a_failed_alternate_keeps_the_low_margin_answer() {
    let ran = run(
        "what is open",
        &select_scalar(OPEN_TASKS),
        0.4,
        Other::Fails,
    );
    assert_eq!(ran.alternates, 1);
    let Ok(TurnOutcome::Answered { cards, chips, .. }) = ran.outcome else {
        panic!("answered")
    };
    assert_eq!(cards.len(), 1);
    assert!(chips.is_empty());
}

#[test]
fn a_cancel_during_the_alternate_cancels_the_turn() {
    let ran = run(
        "what is open",
        &select_scalar(OPEN_TASKS),
        0.4,
        Other::Cancels,
    );
    assert!(matches!(ran.outcome, Err(ModelError::Cancelled)));
    assert!(ran.state.recent_turns.is_empty());
}

#[test]
fn a_read_names_its_app_once_before_generation_ends() {
    for primary in [
        &select_scalar(OPEN_TASKS),
        &format!(
            "$1 = {}; EVAL $1 + 100",
            select_scalar("count(*) FROM tasks")
        ),
    ] {
        let ran = run("how many are open", primary, 0.95, Other::Fails);
        let planned: Vec<&TurnEvent> = ran
            .events
            .iter()
            .filter(|e| matches!(e, TurnEvent::Planned { .. }))
            .collect();
        assert_eq!(
            planned,
            [&TurnEvent::Planned {
                app: "reminders".to_owned()
            }],
            "{primary}"
        );
        assert_eq!(ran.log[..2], ["planned", "generated"]);
    }
}

#[test]
fn a_search_of_everything_and_a_write_name_no_app_early() {
    for primary in [
        &select_scalar("* FROM vault WHERE about('passport')"),
        &format!(
            "do(note.add(title='Copy', body='{}'))",
            select_scalar("* FROM notes ")
        ),
        &select_scalar("* FROM locker_items "),
    ] {
        let ran = run("about the passport", primary, 0.95, Other::Fails);
        assert!(
            !ran.log.iter().any(|name| name == "planned"),
            "{primary}: {:?}",
            ran.log
        );
    }
}
