use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn parked_nonrepeating_task_completion_matches_the_real_vault() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let task_id = "019a1111-1111-7111-8111-aaaaaaaaaaaa";
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let inserted = setup
        .run(
            "task.add",
            json!({"id":task_id, "title":"Review plan", "due":"2026-11-28"}),
        )
        .expect("typed task.add runs");
    assert!(inserted.ok, "{inserted:?}");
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

    let found = session.call("find", &json!({"kind":"task", "text":"Review plan"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Review plan")),
        "{found}"
    );
    let completed = session.call("do", &json!({"verb":"complete", "rows":"@1"}));
    assert!(
        completed["text"]
            .as_str()
            .is_some_and(|text| text.contains("completed")),
        "{completed}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "park patch must match the real Vault write: {drift:#?}"
    );

    let row = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", task_id),
        )
        .expect("registered task read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("task still exists");
    assert_eq!(row.status, "done");
    assert_eq!(row.done_at.as_deref(), Some("2026-11-28T10:30:01.000Z"));
}

#[test]
fn parked_recurring_task_completion_matches_its_vault_successor() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let task_id = "019a1111-1111-7111-8111-bbbbbbbbbbbb";
    let clock = SetClock::at(1_795_687_200_000);
    let setup = Handle::create(&path, clock.clone(), "park-recurring-fixture", "Sam Park")
        .expect("scratch vault founds");
    let inserted = setup
        .run(
            "task.add",
            json!({"id":task_id, "title":"Water plants", "due":"2026-11-28", "rule":"FREQ=DAILY"}),
        )
        .expect("typed recurring task.add runs");
    assert!(inserted.ok, "{inserted:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"task", "text":"Water plants"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Water plants")),
        "{found}"
    );
    let completed = session.call("do", &json!({"verb":"complete", "rows":"@1"}));
    assert!(
        completed["text"]
            .as_str()
            .is_some_and(|text| text.contains("completed")),
        "{completed}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "recurring completion patch diverged from Vault: {drift:#?}"
    );
    let reader = Reader::open(&path).expect("reader opens");
    let current = reader
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", task_id),
        )
        .expect("registered task detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("source task remains");
    assert_eq!(current.status, "done");
    assert!(current.series_id.is_some());
    assert_eq!(current.due.as_deref(), Some("2026-11-28"));
    assert_eq!(current.rule.as_deref(), Some("FREQ=DAILY"));

    let active_tasks = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "task")
                .text("query", "Water plants"),
        )
        .expect("registered task title read succeeds")
        .rows;
    let successor = active_tasks
        .iter()
        .find(|row| row.title == "Water plants" && row.id != task_id)
        .expect("completion created one visible successor")
        .id
        .clone();
    let new_turn = session.user("Undo that completion");
    assert!(
        !new_turn["ends_turn"].as_bool().unwrap_or(false),
        "{new_turn}"
    );
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| { text.contains("undone") && !text.contains("not undone") }),
        "{undone}"
    );
    let undo_drift = session.take_drift();
    assert!(
        undo_drift.is_empty(),
        "recurring completion Undo diverged: {undo_drift:#?}"
    );
    let restored = reader
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", task_id),
        )
        .expect("registered task detail after Undo reads")
        .rows
        .into_iter()
        .next()
        .expect("Undo restores the original task");
    assert_eq!(restored.status, "open");
    let after_undo = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "task")
                .text("query", "Water plants"),
        )
        .expect("registered task title read after Undo succeeds")
        .rows;
    assert!(
        after_undo.iter().all(|row| row.id != successor),
        "Undo must remove the untouched successor; outcome={undone}, drift={undo_drift:#?}, rows={after_undo:?}"
    );
    drop(session);
}

#[test]
fn parked_recurring_task_creation_matches_the_typed_vault_projection() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-recurring-create-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    drop(setup);
    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");

    let result = session.call(
        "create",
        &json!({
            "kind":"task",
            "args":{
                "name":"Water plants",
                "due":"2026-11-28",
                "rule":"FREQ=DAILY",
                "anchor":"completion"
            }
        }),
    );
    assert!(
        result["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "recurring task create must return a successful create outcome: {result}"
    );
    let created_id = result["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "task" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("successful create response names the created task")
        .to_owned();
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "recurring task creation diverged: {drift:#?}"
    );

    let reader = Reader::open(&path).expect("reader opens");
    let rows = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "task")
                .text("query", "Water plants"),
        )
        .expect("registered task title projection succeeds")
        .rows;
    let created = rows
        .iter()
        .find(|row| row.title == "Water plants")
        .expect("new task appears in registered title read");
    assert_eq!(created.id, created_id);
    let detail = reader
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &created_id),
        )
        .expect("registered task detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("created task detail exists");
    assert_eq!(detail.due.as_deref(), Some("2026-11-28"));
    assert_eq!(detail.rule.as_deref(), Some("FREQ=DAILY"));
    assert_eq!(detail.anchor, "completion");
}

#[test]
fn parked_note_person_and_container_creation_match_typed_vault_rows() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-create-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    drop(setup);
    let mut created_ids = BTreeMap::new();
    for (kind, command, args, actual_args) in [
        (
            "person",
            "person.add",
            json!({"name":"Ari","role":"gardener","cadence":14}),
            json!({"title":"Ari","role":"gardener","cadence_days":14}),
        ),
        (
            "note",
            "note.create",
            json!({"name":"Visit notes","body":"Ask about the garden","journal_on":"2026-11-28"}),
            json!({"title":"Visit notes","body":"Ask about the garden","journal_on":"2026-11-28"}),
        ),
        (
            "notebook",
            "container.create",
            json!({"name":"Field notes"}),
            json!({"kind":"notebook","title":"Field notes"}),
        ),
    ] {
        let mut session = open_session(
            &path,
            "2026-11-28T10:30:02".parse().expect("clock parses"),
            "Sam Park",
            Flags {
                writes: Writes::Shadow,
                ..Flags::default()
            },
        )
        .expect("shadow session opens");
        let result = session.call("create", &json!({"kind":kind,"args":args}));
        assert!(
            !result["text"]
                .as_str()
                .unwrap_or_default()
                .starts_with("error:"),
            "create {kind} should run in Shadow: {result}"
        );
        let drift = session.take_drift();
        assert!(
            drift.is_empty(),
            "{kind} patch diverged from Vault: {drift:#?}"
        );
        drop(session);

        let actual = Handle::open(
            &path,
            SetClock::at(1_795_687_200_000),
            &format!("park-shadow-actual-{kind}"),
        )
        .expect("actual command handle opens");
        let committed = actual
            .run(command, actual_args)
            .expect("typed command runs");
        assert!(
            committed.ok,
            "actual {command} should commit: {committed:?}"
        );
        created_ids.insert(
            kind,
            committed.output["id"]
                .as_str()
                .expect("creation returns its entity id")
                .to_owned(),
        );
    }

    let reader = Reader::open(&path).expect("typed reader opens");
    let people = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new().text("kind", "person").text("query", "Ari"),
        )
        .expect("registered person title search reads")
        .rows;
    assert!(
        people
            .iter()
            .any(|row| { row.id == created_ids["person"] && row.title == "Ari" }),
        "new person must appear in the same typed title projection: {people:?}"
    );
    let notes = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "note")
                .text("query", "Visit notes"),
        )
        .expect("registered note title search reads")
        .rows;
    assert!(
        notes
            .iter()
            .any(|row| { row.id == created_ids["note"] && row.title == "Visit notes" }),
        "new note must appear in the same typed title projection: {notes:?}"
    );
    let notebooks = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "notebook")
                .text("query", "Field notes"),
        )
        .expect("registered notebook title search reads")
        .rows;
    assert!(
        notebooks
            .iter()
            .any(|row| { row.id == created_ids["notebook"] && row.title == "Field notes" }),
        "new notebook must appear in the same typed title projection: {notebooks:?}"
    );
}

#[test]
fn parked_account_creation_matches_the_registered_vault_projection() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-account-create-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    drop(setup);
    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");

    let result = session.call(
        "create",
        &json!({"kind":"account", "args":{"name":"Daily use", "type":"checking"}}),
    );
    assert!(
        result["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "account create must return a successful create outcome: {result}"
    );
    let created_id = result["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "account" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("successful create response names the created account");
    let drift = session.take_drift();
    assert!(drift.is_empty(), "account creation diverged: {drift:#?}");

    let account = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::ACCOUNT_BY_ID,
            &Args::new().text("id", created_id),
        )
        .expect("registered account detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("new account detail exists");
    assert_eq!(account.title, "Daily use");
    assert_eq!(account.account_type, "checking");
    assert_eq!(account.opening_minor, 0);
    assert!(account.on_budget);
}

#[test]
fn parked_event_creation_matches_the_registered_calendar_projection() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-calendar-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    drop(setup);
    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");

    let result = session.call(
        "create",
        &json!({
            "kind":"event",
            "args":{
                "name":"Walk with Ari",
                "date":"2026-11-29T14:00",
                "duration":45,
                "description":"Meet by the garden"
            }
        }),
    );
    assert!(
        result["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "event create must return a successful create outcome: {result}"
    );
    let created_id = result["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "event" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("successful create response names the created event");
    let drift = session.take_drift();
    assert!(drift.is_empty(), "event creation diverged: {drift:#?}");

    let event = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", created_id),
        )
        .expect("registered event detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("created event detail exists");
    assert_eq!(event.title, "Walk with Ari");
    assert_eq!(event.starts, "2026-11-29T14:00");
    assert_eq!(event.ends.as_deref(), Some("2026-11-29T14:45"));
    assert_eq!(event.timing, "floating");
    assert_eq!(event.status, "tentative");
    assert_eq!(event.description.as_deref(), Some("Meet by the garden"));
}

#[test]
fn parked_event_description_edit_matches_the_registered_calendar_projection() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let event_id = "019a2222-2222-7222-8222-aaaaaaaaaaaa";
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-calendar-edit-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let created = setup
        .run(
            "event.propose",
            json!({
                "id":event_id,
                "title":"Walk with Ari",
                "starts":"2026-11-29T14:00",
                "ends":"2026-11-29T14:45",
                "timing":"floating",
                "status":"tentative",
                "description":"Meet by the garden"
            }),
        )
        .expect("typed event.propose runs");
    assert!(created.ok, "event fixture commits: {created:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"event", "text":"Walk with Ari"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Walk with Ari")),
        "the event appears in the World used for editing: {found}"
    );
    let edited = session.call(
        "edit",
        &json!({"rows":"@1", "args":{"description":"Meet at the gate"}}),
    );
    assert!(
        !edited["text"]
            .as_str()
            .unwrap_or_default()
            .starts_with("error:"),
        "editing a model-visible event description should succeed: {edited}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "event description edit diverged: {drift:#?}"
    );

    let event = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", event_id),
        )
        .expect("registered event detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("event detail remains present");
    assert_eq!(event.description.as_deref(), Some("Meet at the gate"));
}

#[test]
fn parked_event_response_matches_guest_state_without_fabricating_a_world_change() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let event_id = "019a3333-3333-7333-8333-aaaaaaaaaaaa";
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-calendar-response-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let owner = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new().text("kind", "person").text("query", "Sam Park"),
        )
        .expect("registered person search succeeds")
        .rows
        .into_iter()
        .find(|person| person.title == "Sam Park")
        .expect("founded member is in People");
    let created = setup
        .run(
            "event.propose",
            json!({
                "id":event_id,
                "title":"Walk with Ari",
                "starts":"2026-11-29T14:00",
                "ends":"2026-11-29T14:45",
                "timing":"floating",
                "status":"tentative",
                "guests":[{"person_id":owner.id}]
            }),
        )
        .expect("typed event.propose runs");
    assert!(created.ok, "event fixture commits: {created:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"event", "text":"Walk with Ari"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Walk with Ari")),
        "invited event appears in World: {found}"
    );
    let answered = session.call(
        "do",
        &json!({"verb":"respond", "rows":"@1", "args":{"answer":"accepted"}}),
    );
    assert!(
        answered["text"]
            .as_str()
            .is_some_and(|text| text.contains("answered")),
        "the member's invited response should succeed: {answered}"
    );
    let drift = session.take_drift();
    assert!(drift.is_empty(), "response diverged from World: {drift:#?}");

    let guest = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::GUESTS,
            &Args::new().text("event_id", event_id),
        )
        .expect("registered event guest read succeeds")
        .rows
        .into_iter()
        .find(|guest| guest.person_id.as_deref() == Some(&owner.id))
        .expect("invited member remains a guest");
    assert_eq!(guest.status, "accepted");
}
