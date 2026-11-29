//! NativeSession's Run-mode adapter applies a confirmed batch atomically and retries by key.

use centraid_assist::native::door::{AtomicPlan, AtomicStep, Call, Door, Ran};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, commands_run, watch};
use centraid_vault::history;
use serde_json::{Value, json};

struct Steps(Vec<AtomicStep>);

impl AtomicPlan for Steps {
    fn next(&mut self, completed: &[Ran]) -> Option<AtomicStep> {
        self.0.get(completed.len()).cloned()
    }
}

fn step(key: &str, command: &'static str, input: Value) -> AtomicStep {
    AtomicStep {
        key: key.to_owned(),
        call: Call::bare(command),
        input,
    }
}

fn setup(label: &str) -> (tempfile::TempDir, Handle) {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let handle = Handle::create(&path, SetClock::at(1_795_687_200_000), label, "Sam Park")
        .expect("scratch vault founds");
    (dir, handle)
}

#[test]
fn atomic_batch_commits_create_edit_once_and_replay_does_not_duplicate() {
    const TASK: &str = "019a4444-4444-7444-8444-aaaaaaaaaaaa";
    let (_dir, handle) = setup("native-atomic-success");
    watch(&handle.path);
    let mut plan = Steps(vec![
        step(
            "native-atomic-create",
            "task.add",
            json!({"id":TASK,"title":"Before"}),
        ),
        step(
            "native-atomic-edit",
            "task.edit",
            json!({"id":TASK,"title":"After"}),
        ),
    ]);

    let done = handle
        .act_atomic(&mut plan)
        .expect("both commands commit in one transaction");
    assert_eq!(done.runs.len(), 2);
    assert!(done.tables.iter().any(|table| table == "task"));
    assert!(
        done.settled_entities
            .iter()
            .any(|row| row.id == TASK && row.created)
    );
    let row = Reader::open(&handle.path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", TASK),
        )
        .expect("typed task read succeeds");
    assert_eq!(row.rows.len(), 1);
    assert_eq!(row.rows[0].title, "After");

    let mut retry = Steps(vec![
        step(
            "native-atomic-create",
            "task.add",
            json!({"id":TASK,"title":"Before"}),
        ),
        step(
            "native-atomic-edit",
            "task.edit",
            json!({"id":TASK,"title":"After"}),
        ),
    ]);
    let replay = handle
        .act_atomic(&mut retry)
        .expect("the same step keys replay successfully");
    assert_eq!(replay.runs.len(), 2);
    assert!(replay.tables.is_empty(), "replay performs no writes");
    assert!(replay.settled_entities.is_empty());
    let row = Reader::open(&handle.path)
        .expect("typed reader reopens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", TASK),
        )
        .expect("typed task reread succeeds");
    assert_eq!(row.rows.len(), 1, "replay cannot create another task");
    assert_eq!(row.rows[0].title, "After");
    assert_eq!(
        commands_run(&handle.path)
            .into_iter()
            .map(|((command, outcome), count)| (command, outcome, count))
            .collect::<Vec<_>>(),
        vec![
            ("task.add".to_owned(), "executed".to_owned(), 1),
            ("task.edit".to_owned(), "executed".to_owned(), 1),
        ],
        "only committed commands advance the harness counters"
    );
}

#[test]
fn outer_commit_labels_history_as_the_confirmed_assistant_turn() {
    const TASK: &str = "019a4444-4444-7444-8444-eeeeeeeeeeee";
    let (_dir, handle) = setup("native-atomic-history-label");
    handle
        .must("task.add", json!({"id":TASK,"title":"Before confirmation"}))
        .expect("fixture task is created before the confirmed turn");
    watch(&handle.path);
    let mut plan = Steps(vec![
        step(
            "native-history-edit-one",
            "task.edit",
            json!({"id":TASK,"title":"Intermediate"}),
        ),
        step(
            "native-history-edit-two",
            "task.edit",
            json!({"id":TASK,"title":"After confirmation"}),
        ),
    ]);
    handle
        .act_atomic(&mut plan)
        .expect("both edits settle in one Assistant turn");

    let earlier = handle
        .vault
        .read(|connection| history::earlier_versions(connection, TASK, None, 10))
        .expect("the settled history reads");
    assert!(
        !earlier.versions.is_empty(),
        "the edited entity has history"
    );
    assert!(
        earlier
            .versions
            .iter()
            .all(|version| version.by == history::Who::Assistant
                && version.cause == "assist.confirm"),
        "outer commit overwrites nested handler metadata: {:#?}",
        earlier.versions
    );
}

#[test]
fn later_refusal_rolls_back_rows_history_keys_and_harness_counters() {
    const TASK: &str = "019a4444-4444-7444-8444-bbbbbbbbbbbb";
    const MISSING: &str = "019a4444-4444-7444-8444-cccccccccccc";
    let (_dir, handle) = setup("native-atomic-rollback");
    watch(&handle.path);
    let mut plan = Steps(vec![
        step(
            "native-atomic-rollback-create",
            "task.add",
            json!({"id":TASK,"title":"Must roll back"}),
        ),
        step(
            "native-atomic-rollback-refuse",
            "task.edit",
            json!({"id":MISSING,"title":"Missing task"}),
        ),
    ]);

    let failure = handle
        .act_atomic(&mut plan)
        .expect_err("the second command refuses and rolls back the first");
    assert_eq!(failure.step, 1);
    assert!(failure.ran.as_ref().is_some_and(|ran| !ran.ok));
    assert!(
        failure
            .ran
            .as_ref()
            .and_then(|ran| ran.reason.as_deref())
            .is_some_and(|reason| reason.contains(MISSING)),
        "step failure preserves its command detail: {failure:?}"
    );
    let row = Reader::open(&handle.path)
        .expect("typed reader opens after refusal")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", TASK),
        )
        .expect("typed read after refusal succeeds");
    assert!(row.rows.is_empty(), "the first command did not land");
    assert!(
        handle
            .vault
            .recall_key("native-atomic-rollback-create")
            .unwrap()
            .is_none()
    );
    assert!(
        handle
            .vault
            .recall_key("native-atomic-rollback-refuse")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        handle
            .vault
            .read(|connection| history::head(connection, TASK))
            .expect("history read succeeds"),
        0,
        "the rolled-back create left no revision"
    );
    assert!(
        commands_run(&handle.path).is_empty(),
        "rollback emits no counters"
    );
}

#[test]
fn sealed_locker_retry_uses_semantic_input_for_idempotency() {
    const ITEM: &str = "019a4444-4444-7444-8444-dddddddddddd";
    let (_dir, handle) = setup("native-atomic-sealed-retry");
    watch(&handle.path);
    let secret = "session-only-atomic-secret";
    let item = json!({
        "item_id": ITEM,
        "type": "login",
        "title": "Bank",
        "fields": [{"field_key":"password", "value":secret}]
    });
    let mut first = Steps(vec![step(
        "native-sealed-add",
        "locker.add_item",
        item.clone(),
    )]);
    let done = handle
        .act_atomic(&mut first)
        .expect("the harness seals and stores the secret");
    assert_eq!(done.runs.len(), 1);
    assert!(done.tables.iter().any(|table| table == "locker_item_field"));

    let mut retry = Steps(vec![step("native-sealed-add", "locker.add_item", item)]);
    let replay = handle
        .act_atomic(&mut retry)
        .expect("randomized ciphertext does not change semantic action identity");
    assert!(replay.tables.is_empty());
    assert!(replay.settled_entities.is_empty());
    assert_eq!(
        commands_run(&handle.path)
            .into_iter()
            .map(|((command, outcome), count)| (command, outcome, count))
            .collect::<Vec<_>>(),
        vec![("locker.add_item".to_owned(), "executed".to_owned(), 1)]
    );
}
