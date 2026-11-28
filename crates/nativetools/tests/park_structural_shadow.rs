use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const TASK_ID: &str = "019a3333-3333-7333-8333-aaaaaaaaaaaa";
const LIST_A: &str = "019a3333-3333-7333-8333-bbbbbbbbbbbb";
const LIST_B: &str = "019a3333-3333-7333-8333-cccccccccccc";

#[test]
fn moving_a_task_into_a_list_matches_typed_vault_world() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-structural-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    for (id, title) in [(LIST_A, "Garden"), (LIST_B, "Household")] {
        let list = setup
            .must(
                "container.create",
                json!({"id":id,"kind":"task_list","title":title}),
            )
            .expect("typed task list creation succeeds");
        assert_eq!(list["id"], id);
    }
    let task = setup
        .must(
            "task.add",
            json!({"id":TASK_ID,"title":"Water seedlings","due":"2026-11-28"}),
        )
        .expect("typed task creation succeeds");
    assert_eq!(task["id"], TASK_ID);
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"task","text":"Water seedlings"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Water seedlings")),
        "task is reachable: {found}"
    );
    let destination = session.call("find", &json!({"kind":"list","text":"Household"}));
    assert!(
        destination["text"]
            .as_str()
            .is_some_and(|text| text.contains("Household")),
        "task list is reachable: {destination}"
    );
    let moved = session.call(
        "do",
        &json!({"verb":"add_to","rows":"@1","args":{"to":"@2"},"more":true}),
    );
    assert!(
        moved["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "task should move through the normal action route: {moved}"
    );
    let move_drift = session.take_drift();
    assert!(
        move_drift.is_empty(),
        "Task AddTo diverged from Vault: {move_drift:#?}"
    );
    let new_turn = session.user("Undo that move");
    assert!(
        !new_turn["ends_turn"].as_bool().unwrap_or(false),
        "Undo request starts a normal turn: {new_turn}"
    );
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone") && !text.contains("not undone")),
        "Task AddTo inverse should restore Inbox membership: {undone}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "entity.move Undo diverged from Vault: {drift:#?}"
    );
    drop(session);

    let task = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", TASK_ID),
        )
        .expect("registered task query succeeds")
        .rows
        .into_iter()
        .next()
        .expect("task exists");
    assert_eq!(task.parent_id, None);
}
