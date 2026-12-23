use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_core::handle::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::locker as reads;
use centraid_domain::read::Args;
use wire::shell_effect_result::Outcome;

use super::room_support::{
    background, cancelled, first, foreground, key_of, open, owner_answer, owner_prompt, passed,
    phone, reader, status_of, tap, text,
};

const CSV: &str = "name,url,username,password\n\
    Forge,https://forge.example/login,ada,made-up-one\n\
    Harbour,https://harbour.example,ada@example.com,made-up-two\n\
    Kiln,https://kiln.example,ada,made-up-three\n\
    Quarry,https://quarry.example,ada,made-up-four\n";
const SECRETS: [&str; 5] = [
    "made-up-one",
    "made-up-two",
    "made-up-three",
    "made-up-four",
    "made-up-old",
];

struct Phone {
    dir: tempfile::TempDir,
    handle: Handle,
}

impl Phone {
    fn new(name: &str, open: bool) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), name);
        if open {
            handle.locker_unlock().expect("unlock");
        }
        Self { dir, handle }
    }

    fn copy(&self, contents: &str) -> PathBuf {
        let path = self.dir.path().join("copy-to-read");
        std::fs::write(&path, contents).expect("the shell's own copy");
        path
    }

    fn start(&self) -> wire::RoomShown {
        open(&self.handle, "import/locker", false)
    }

    fn choose(&self, start: &wire::RoomShown, answer: Outcome) -> wire::RoomResponse {
        let asked = tap(&self.handle, start.instance, "import/choose");
        let [effect] = &asked.effects[..] else {
            panic!("one question: {:?}", asked.effects);
        };
        let Some(wire::shell_effect::Kind::PickFile(pick)) = &effect.kind else {
            panic!("a file is asked for: {effect:?}");
        };
        assert!(pick.temporary && !pick.multiple);
        super::room_support::room_call(
            &self.handle,
            wire::room_request::Kind::Send(wire::RoomSend {
                instance: start.instance,
                event: Some(wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::EffectResult(
                        wire::ShellEffectResult {
                            effect_id: effect.effect_id,
                            outcome: Some(answer),
                        },
                    )),
                }),
            }),
        )
    }

    fn review(&self, contents: &str) -> wire::RoomShown {
        let start = self.start();
        let path = self.copy(contents);
        let shown = first(self.choose(&start, picked(&path, "passwords.csv")));
        assert!(!path.exists(), "the copy is gone once it is read");
        shown
    }

    fn titles(&self) -> Vec<String> {
        reader(&self.handle)
            .run(
                &reads::ITEMS,
                &Args::new().text("item_type", "").int("codes_only", 0),
            )
            .expect("items")
            .rows
            .into_iter()
            .map(|item| item.title)
            .collect()
    }
}

fn picked(path: &Path, name: &str) -> Outcome {
    Outcome::Picked(wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            path: path.to_str().expect("a path").to_owned(),
            name: name.to_owned(),
            media_type: "text/csv".to_owned(),
            ..Default::default()
        }],
    })
}

fn no_secret(shown: &wire::RoomShown) {
    let drawn = format!("{shown:?}");
    for secret in SECRETS {
        assert!(!drawn.contains(secret), "a page draws a password");
    }
}

fn title(shown: &wire::RoomShown) -> String {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header")
        .title
        .clone()
}

#[test]
fn a_file_is_shown_first_then_added_once_with_one_undo() {
    let phone = Phone::new("import-review", true);
    let review = phone.review(CSV);
    assert_eq!(key_of(&review), "locker/import");
    assert!(review.room.as_ref().expect("room").secure);
    assert_eq!(title(&review), "4 new logins");
    let page = text(&review);
    for said in [
        "From passwords.csv",
        "Forge",
        "ada@example.com",
        "All 4 logins",
        "Delete the file when you’re done.",
        "Add 4 logins",
    ] {
        assert!(page.contains(said), "{said} in {page}");
    }
    assert!(!page.contains("Quarry"), "the fourth waits behind All");
    no_secret(&review);
    assert!(phone.titles().is_empty(), "nothing is written yet");

    let all = first(tap(&phone.handle, review.instance, "import/all"));
    assert!(text(&all).contains("Quarry"));
    no_secret(&all);
    tap(&phone.handle, all.instance, "back");

    let added = first(tap(&phone.handle, review.instance, "import/add"));
    assert_eq!(key_of(&added), "locker");
    let status = status_of(&added).expect("what was done");
    assert_eq!(status.sentence, "4 logins added.");
    no_secret(&added);
    assert_eq!(phone.titles(), ["Forge", "Harbour", "Kiln", "Quarry"]);
    assert!(
        phone.handle.locker_import_preview().is_none(),
        "what was read is dropped"
    );

    let undone = first(tap(
        &phone.handle,
        added.instance,
        &status.action_selector_id,
    ));
    assert_eq!(key_of(&undone), "locker");
    assert!(phone.titles().is_empty(), "one Undo takes all of them back");
}

#[test]
fn a_login_with_an_older_password_can_still_be_taken_back() {
    let phone = Phone::new("import-history", true);
    let review = phone.review(
        r#"{"encrypted":false,"items":[{"type":1,"name":"Forge",
            "login":{"username":"ada","password":"made-up-one"},
            "passwordHistory":[{"lastUsedDate":"2025-02-20T12:00:00Z","password":"made-up-old"}]}]}"#,
    );
    assert_eq!(title(&review), "1 new login");
    let added = first(tap(&phone.handle, review.instance, "import/add"));
    assert_eq!(phone.titles(), ["Forge"]);
    let undo = &status_of(&added).expect("status").action_selector_id;
    tap(&phone.handle, added.instance, undo);
    assert!(phone.titles().is_empty());
}

#[test]
fn what_is_already_in_locker_is_told_and_not_added_twice() {
    let phone = Phone::new("import-twice", true);
    let review = phone.review(CSV);
    tap(&phone.handle, review.instance, "import/add");

    let mut again = CSV.to_owned();
    again.push_str("Tannery,https://tannery.example,ada,made-up-five\n");
    let review = phone.review(&again);
    assert_eq!(title(&review), "1 new login");
    assert!(text(&review).contains("4 are already in Locker and won’t be added twice."));

    let review = phone.review(CSV);
    assert_eq!(title(&review), "Nothing new");
    let page = text(&review);
    assert!(page.contains("Done") && !page.contains("Cancel"), "{page}");
    let done = first(tap(&phone.handle, review.instance, "import/done"));
    assert_eq!(key_of(&done), "locker");
    assert_eq!(phone.titles().len(), 4);
}

#[test]
fn a_long_file_is_drawn_a_page_at_a_time() {
    let phone = Phone::new("import-long", true);
    let mut long = "name,url,username,password\n".to_owned();
    for n in 100..220 {
        long.push_str(&format!("Site {n},https://s{n}.example,ada,made-up-{n}\n"));
    }
    let review = phone.review(&long);
    let all = first(tap(&phone.handle, review.instance, "import/all"));
    let page = text(&all);
    assert!(page.contains("Site 149") && !page.contains("Site 150"));
    let more = tap(&phone.handle, all.instance, "section/import/next");
    let page = text(&first(more));
    assert!(page.contains("Site 199") && !page.contains("Site 200"));
}

#[test]
fn a_file_chosen_while_locker_is_locked_waits_for_the_owner() {
    let phone = Phone::new("import-locked", false);
    let start = phone.start();
    assert_eq!(key_of(&start), "import/locker", "no wall before the picker");
    let path = phone.copy(CSV);
    let asked = phone.choose(&start, picked(&path, "passwords.csv"));
    let prompt = owner_prompt(&asked).expect("the owner is asked first");
    assert!(phone.handle.locker_import_preview().is_none());

    owner_answer(&phone.handle, start.instance, prompt, cancelled());
    assert!(!path.exists(), "a cancelled choice leaves no copy");
    assert!(!phone.handle.locker_unlocked());

    let path = phone.copy(CSV);
    let asked = phone.choose(&start, picked(&path, "passwords.csv"));
    let prompt = owner_prompt(&asked).expect("asked again");
    let review = first(owner_answer(
        &phone.handle,
        start.instance,
        prompt,
        passed(),
    ));
    assert_eq!(key_of(&review), "locker/import");
    assert_eq!(title(&review), "4 new logins");
    assert!(!path.exists());
}

#[test]
fn leaving_or_locking_closes_the_file() {
    let phone = Phone::new("import-leave", true);
    let review = phone.review(CSV);
    assert!(phone.handle.locker_import_preview().is_some());
    tap(&phone.handle, review.instance, "import/cancel");
    assert!(phone.handle.locker_import_preview().is_none());

    let review = phone.review(CSV);
    background(&phone.handle);
    assert!(phone.handle.locker_import_preview().is_none());
    foreground(&phone.handle);
    phone.handle.locker_unlock().expect("unlock");
    for shown in &tap(&phone.handle, review.instance, "import/add").shown {
        no_secret(shown);
    }
    assert!(phone.titles().is_empty(), "nothing is added after a lock");
}

#[test]
fn a_file_that_cannot_be_used_is_said_and_nothing_opens() {
    let phone = Phone::new("import-bad", true);
    let start = phone.start();
    let path = phone.copy("this is, not\na password file");
    let answer = first(phone.choose(&start, picked(&path, "list.csv")));
    assert_eq!(key_of(&answer), "import/locker");
    let status = status_of(&answer).expect("why not");
    assert!(status.refused);
    assert!(!path.exists());

    let stopped = phone.choose(
        &start,
        Outcome::Failed(wire::ShellFailed {
            reason: "cancelled".to_owned(),
            cancelled: true,
            ..Default::default()
        }),
    );
    assert!(
        stopped
            .shown
            .iter()
            .all(|shown| status_of(shown).is_none_or(|status| !status.refused))
    );
}

#[test]
fn import_is_offered_in_more_and_on_the_empty_page_of_an_open_locker() {
    let phone = Phone::new("import-offered", false);
    let wall = open(&phone.handle, "locker", true);
    assert!(!text(&wall).contains("Import from a file"));
    phone.handle.locker_unlock().expect("unlock");
    for row in ["empty/import", "more/import"] {
        let page = open(&phone.handle, "locker", true);
        let start = first(tap(&phone.handle, page.instance, row));
        assert_eq!(key_of(&start), "import/locker");
        assert_eq!(start.room.as_ref().expect("room").hue_key, "locker");
    }
    let review = phone.review(CSV);
    tap(&phone.handle, review.instance, "import/add");
    let page = open(&phone.handle, "locker", true);
    let words = text(&page);
    assert!(words.contains("Forge") && words.contains("Import from a file"));
}
