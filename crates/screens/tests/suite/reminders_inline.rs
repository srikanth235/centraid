use centraid_api_proto::core_v1::{self as wire, RoomAutosavePhase as Phase, RoomShown};
use centraid_core::Handle;
use centraid_domain::apps::{
    entity::REVISION_HEAD,
    notes::{MENTIONS, NOTE_TAGS},
    reminders::{BY_ID, TaskDetail},
};
use centraid_domain::read::Args;
use serde_json::json;

use crate::promise_support::{command, last, open, push, read, rendered, send, tap, text_change};
use crate::room_support::{background, change_moment, key_of, status_of};

struct Page {
    h: Handle,
    id: String,
    shown: RoomShown,
    _dir: tempfile::TempDir,
}

impl Page {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let h = crate::promise_support::phone(dir.path(), "edit-reminder");
        let id = command(
            &h,
            "task.add",
            json!({"title":"Paint","due":"2027-04-02","reminders":[60]}),
            "new",
        )["id"]
            .as_str()
            .expect("task")
            .to_owned();
        open(&h, "reminders/inbox");
        let shown = push(&h, &format!("reminders/task/{id}"));
        Self {
            h,
            id,
            shown,
            _dir: dir,
        }
    }

    fn args(&self) -> Args {
        Args::new().text("id", &self.id)
    }
    fn task(&self) -> TaskDetail {
        read(&self.h, &BY_ID, &self.args()).remove(0)
    }
    fn revision(&self) -> i64 {
        read(&self.h, &REVISION_HEAD, &self.args())[0].seq
    }
    fn send(&self, shown: &RoomShown, event: wire::room_event::Kind) -> RoomShown {
        last(send(&self.h, shown, event))
    }
    fn type_in(
        &self,
        shown: &RoomShown,
        control: &wire::RoomInlineText,
        seq: u64,
        value: &str,
    ) -> RoomShown {
        self.send(
            shown,
            text_change(
                &control.field.as_ref().expect("field").selector_id,
                seq,
                value,
            ),
        )
    }
}

fn blocks(page: &RoomShown) -> &[wire::RoomBlock] {
    let Some(wire::room::State::Ready(ready)) = &page.room.as_ref().expect("room").state else {
        panic!("expected detail")
    };
    &ready.blocks
}

fn hero(page: &RoomShown) -> &wire::RoomHero {
    blocks(page)
        .iter()
        .find_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Hero(h)) => Some(h),
            _ => None,
        })
        .expect("hero")
}

fn fact<'a>(page: &'a RoomShown, label: &str) -> &'a wire::RoomFact {
    blocks(page)
        .iter()
        .find_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Facts(card)) => {
                card.facts.iter().find(|f| f.label == label)
            }
            _ => None,
        })
        .expect("fact")
}

fn notes(page: &RoomShown) -> &wire::RoomInlineText {
    hero(page)
        .body_edit
        .as_deref()
        .or_else(|| fact(page, "Add notes").edit.as_ref())
        .expect("notes")
}

fn value(control: &wire::RoomInlineText) -> &wire::RoomText {
    let Some(wire::room_field::Input::Text(text)) = &control.field.as_ref().expect("field").input
    else {
        panic!("text")
    };
    text
}

#[test]
fn a_saved_title_is_literal_and_changes_once_on_done_while_blank_reverts() {
    let p = Page::new();
    let before = p.task();
    let control = hero(&p.shown).title_edit.as_ref().expect("title");
    assert!(control.autosave.is_none() && control.autosave_selector_id.is_empty());
    let title = "Call tomorrow 9am #travel";
    let typed = p.type_in(&p.shown, control, 1, title);
    assert_eq!(p.task(), before);
    let saved = p.send(&typed, tap(&control.finish_selector_id));
    assert_eq!(
        status_of(&saved).expect("saved").action_selector_id,
        "status/undo"
    );
    let mut after = before.clone();
    after.title = title.to_owned();
    assert_eq!(p.task(), after);
    assert_eq!(p.revision(), 1);
    assert!(read(&p.h, &NOTE_TAGS, &p.args()).is_empty());
    let undone = p.send(&saved, tap("status/undo"));
    assert_eq!(p.task(), before);
    let control = hero(&undone).title_edit.as_ref().expect("title");
    let typed = p.type_in(&undone, control, 2, "   ");
    let empty = p.send(&typed, tap(&control.finish_selector_id));
    assert_eq!(
        value(hero(&empty).title_edit.as_ref().expect("title")).value,
        before.title
    );
    assert_eq!(p.task(), before);
    assert_eq!(p.revision(), 2);
}

#[test]
fn autosave_keeps_add_notes_in_place_and_a_date_pick_cannot_lose_later_typing() {
    for explicit_finish in [true, false] {
        let p = Page::new();
        let edit = notes(&p.shown);
        assert_eq!(edit.field.as_ref().expect("field").hint, "Add notes");
        let draft = p.type_in(&p.shown, edit, 1, "First");
        assert!(p.task().description.is_none());
        assert_eq!(
            notes(&draft).autosave.as_ref().expect("draft").phase,
            Phase::Dirty as i32
        );
        let autosaved = p.send(&draft, tap(&edit.autosave_selector_id));
        assert!(hero(&autosaved).body_edit.is_none());
        assert_eq!(
            notes(&autosaved).autosave.as_ref().expect("saved").phase,
            Phase::Saved as i32
        );
        assert_eq!(
            notes(&autosaved).finish_selector_id,
            edit.finish_selector_id
        );
        assert_eq!(p.task().description.as_deref(), Some("First"));
        let more = p.type_in(&autosaved, edit, 2, "First and second");
        let due_id = fact(&more, "Due").open_selector_id.clone();
        let at_pick = if explicit_finish {
            p.send(&more, tap(&edit.finish_selector_id))
        } else {
            more
        };
        let updated = last(change_moment(&p.h, at_pick.instance, &due_id, "2027-04-05"));
        assert_eq!(p.task().description.as_deref(), Some("First and second"));
        assert_eq!(p.task().due.as_deref(), Some("2027-04-05"));
        assert_eq!(p.revision(), 3);
        assert!(hero(&updated).body_edit.is_some());
        let undone = p.send(&updated, tap("status/undo"));
        assert_eq!(p.task().due.as_deref(), Some("2027-04-02"));
        assert_eq!(p.task().description.as_deref(), Some("First and second"));
        send(&p.h, &undone, tap(&edit.autosave_selector_id));
        assert_eq!(p.revision(), 4);
    }
}

#[test]
fn list_priority_and_back_finish_the_current_text_before_leaving() {
    for action in ["Priority", "List", "Back", "Dismiss", "Background"] {
        let p = Page::new();
        let work = command(
            &p.h,
            "container.create",
            json!({"kind":"task_list","title":"Work"}),
            "work",
        )["id"]
            .as_str()
            .expect("list")
            .to_owned();
        let typed = p.type_in(&p.shown, notes(&p.shown), 1, "Remember blue");
        match action {
            "Background" => {
                background(&p.h);
            }
            "Back" | "Dismiss" => {
                let back = if action == "Back" {
                    tap("back")
                } else {
                    wire::room_event::Kind::Dismissed(wire::RoomDismissed {})
                };
                assert_eq!(key_of(&p.send(&typed, back)), "reminders/inbox");
            }
            _ => {
                let sheet = p.send(&typed, tap(&fact(&typed, action).open_selector_id));
                let choice = if action == "List" { work.as_str() } else { "1" };
                let selected = p.send(&sheet, tap(&format!("pick/{choice}")));
                assert_eq!(selected.instance, p.shown.instance);
                if action == "List" {
                    assert_eq!(p.task().parent_id, Some(work));
                } else {
                    assert_eq!(p.task().priority, 1);
                }
            }
        }
        assert_eq!(
            p.task().description.as_deref(),
            Some("Remember blue"),
            "{action}"
        );
    }
}

#[test]
fn a_refused_autosave_keeps_the_draft_on_retry_back_and_dismiss() {
    let p = Page::new();
    let typed = p.type_in(&p.shown, notes(&p.shown), 1, "Keep my draft");
    command(
        &p.h,
        "task.edit",
        json!({"id":p.id,"description":"Newer words"}),
        "outside",
    );
    let mut current = p.send(&typed, tap(&notes(&typed).autosave_selector_id));
    let save = notes(&current).autosave.as_ref().expect("retry");
    assert_eq!(save.phase, Phase::Refused as i32);
    assert_eq!(save.reload_label, "Try again");
    current = p.send(&current, tap(&save.reload_selector_id));
    assert!(status_of(&current).expect("refusal").refused);
    for leave in [
        tap("back"),
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ] {
        let question = p.send(&current, leave);
        assert!(rendered(&question).contains("Discard changes?"));
        current = p.send(&question, tap("confirm/no"));
        assert_eq!(current.instance, p.shown.instance);
        assert_eq!(value(notes(&current)).value, "Keep my draft");
        assert_eq!(
            notes(&current).autosave.as_ref().expect("status").phase,
            Phase::Refused as i32
        );
        assert_eq!(p.task().description.as_deref(), Some("Newer words"));
    }
    let question = p.send(&current, tap("back"));
    let list = p.send(&question, tap("confirm/yes"));
    assert_eq!(key_of(&list), "reminders/inbox");
    assert_eq!(p.task().description.as_deref(), Some("Newer words"));
    assert_eq!(p.revision(), 1);
}

#[test]
fn a_discarded_draft_on_a_directly_opened_reminder_leaves_for_reminders() {
    let p = Page::new();
    let shown = open(&p.h, &format!("reminders/task/{}", p.id));
    let typed = p.type_in(&shown, notes(&shown), 1, "Local draft");
    command(
        &p.h,
        "task.edit",
        json!({"id":p.id,"description":"Newer words"}),
        "outside",
    );
    let refused = p.send(&typed, tap(&notes(&typed).autosave_selector_id));
    assert!(status_of(&refused).expect("refusal").refused);
    let question = p.send(&refused, tap("back"));
    let list = p.send(&question, tap("confirm/yes"));
    assert_eq!(key_of(&list), "reminders");
    assert_eq!(p.task().description.as_deref(), Some("Newer words"));
    assert_eq!(p.revision(), 1);
}

#[test]
fn picking_a_mention_in_saved_reminder_notes_keeps_the_actual_note_link() {
    let p = Page::new();
    let id = command(
        &p.h,
        "note.create",
        json!({"title":"Brushes","body":"Supplies"}),
        "note",
    )["id"]
        .as_str()
        .expect("note")
        .to_owned();
    command(
        &p.h,
        "note.create",
        json!({"title":"Brushes","body":"Other supplies"}),
        "other-note",
    );
    let edit = notes(&p.shown);
    let typed = p.type_in(&p.shown, edit, 1, "Buy @Bru");
    let selector = format!("mention:inline/description/{id}");
    let choices = &value(notes(&typed))
        .suggest
        .as_ref()
        .expect("suggest")
        .candidates;
    let chosen = choices
        .iter()
        .find(|c| c.selector_id == selector)
        .expect("mention");
    let picked = p.send(&typed, tap(&chosen.selector_id));
    assert_eq!(p.revision(), 0);
    assert_eq!(value(notes(&picked)).value, "Buy [[Brushes]]");
    let finished = p.send(&picked, tap(&edit.finish_selector_id));
    assert_eq!(p.task().description.as_deref(), Some("Buy [[Brushes]]"));
    assert_eq!(
        read(&p.h, &MENTIONS, &p.args())[0].to_id.as_ref(),
        Some(&id)
    );
    let next = p.type_in(&finished, notes(&finished), 2, "Buy [[Brushes]] today");
    let saved = p.send(&next, tap(&notes(&next).autosave_selector_id));
    assert_eq!(
        read(&p.h, &MENTIONS, &p.args())[0].to_id.as_ref(),
        Some(&id)
    );
    let empty = p.type_in(&saved, notes(&saved), 3, "");
    p.send(&empty, tap(&notes(&empty).finish_selector_id));
    assert_eq!(p.task().description, None);
    assert!(read(&p.h, &MENTIONS, &p.args()).is_empty());
}

#[test]
fn repeat_never_opens_the_repeat_field_while_due_still_uses_the_picker() {
    let p = Page::new();
    assert!(p.task().rule.is_none());
    assert!(fact(&p.shown, "Due").moment.is_some());
    let editor = p.send(&p.shown, tap(&fact(&p.shown, "Repeat").open_selector_id));
    assert_eq!(key_of(&editor), format!("reminders/task/{}/edit", p.id));
    assert!(blocks(&editor).iter().any(|block|matches!(&block.kind,Some(wire::room_block::Kind::Form(form)) if form.fields.iter().any(|field|field.focused&&field.selector_id=="field/repeat"))));
    assert_eq!(p.revision(), 0);
}

#[test]
fn old_autosaves_and_blurs_cannot_commit_the_title_being_typed() {
    let p = Page::new();
    let first = notes(&p.shown);
    let typed = p.type_in(&p.shown, first, 1, "Oil paint");
    let next = p.type_in(
        &typed,
        hero(&typed).title_edit.as_ref().expect("title"),
        1,
        "Canvas",
    );
    assert_eq!(p.task().description.as_deref(), Some("Oil paint"));
    for late in [&first.autosave_selector_id, &first.finish_selector_id] {
        send(&p.h, &next, tap(late));
        assert_eq!(p.revision(), 1);
        assert_eq!(p.task().title, "Paint");
    }
    p.send(
        &next,
        tap(&hero(&next)
            .title_edit
            .as_ref()
            .expect("title")
            .finish_selector_id),
    );
    assert_eq!(p.task().title, "Canvas");
    assert_eq!(p.revision(), 2);
}

#[test]
fn first_input_after_a_concurrent_redraw_keeps_the_draft_but_cannot_replace_fresher_words() {
    let p = Page::new();
    let original = notes(&p.shown);
    command(
        &p.h,
        "task.edit",
        json!({"id":p.id, "description":"Another writer"}),
        "other",
    );
    let redrawn = last(crate::room_support::foreground(&p.h));
    assert_eq!(value(notes(&redrawn)).value, "Another writer");
    let stale = p.type_in(&redrawn, original, 1, "Local draft");
    assert!(status_of(&stale).expect("stale input").refused);
    assert_eq!(value(notes(&stale)).value, "Local draft");
    let refused = p.send(&stale, tap(&original.finish_selector_id));
    assert!(status_of(&refused).expect("stale finish").refused);
    assert_eq!(p.task().description.as_deref(), Some("Another writer"));
    assert_eq!(p.revision(), 1);
}

#[test]
fn an_imported_note_longer_than_the_form_limit_keeps_its_tail_on_first_edit() {
    let p = Page::new();
    let original = format!("{} end", "🖌".repeat(4100));
    command(
        &p.h,
        "task.edit",
        json!({"id":p.id, "description":original}),
        "import",
    );
    let page = push(&p.h, &format!("reminders/task/{}", p.id));
    let control = notes(&page);
    assert_eq!(value(control).max_chars, 0);
    let changed = format!("New {original}");
    let typed = p.type_in(&page, control, 1, &changed);
    p.send(&typed, tap(&control.autosave_selector_id));
    assert_eq!(p.task().description, Some(changed));
}

#[test]
fn back_commits_the_title_and_carries_one_undo_to_the_list() {
    let p = Page::new();
    let title = hero(&p.shown).title_edit.as_ref().expect("title");
    let typed = p.type_in(&p.shown, title, 1, "Canvas");
    let returned = p.send(&typed, tap("back"));
    assert_eq!(key_of(&returned), "reminders/inbox");
    assert_eq!(p.task().title, "Canvas");
    assert_eq!(
        status_of(&returned)
            .expect("title saved")
            .action_selector_id,
        "status/undo"
    );
    p.send(&returned, tap("status/undo"));
    assert_eq!(p.task().title, "Paint");
    assert_eq!(p.revision(), 2);
}

#[test]
fn undo_of_an_earlier_change_must_not_revert_the_title_flushed_by_that_tap() {
    let p = Page::new();
    let changed = last(change_moment(
        &p.h,
        p.shown.instance,
        &fact(&p.shown, "Due").open_selector_id,
        "2027-04-09",
    ));
    let title = hero(&changed).title_edit.as_ref().expect("title");
    let typed = p.type_in(&changed, title, 1, "Canvas");
    assert_eq!(
        status_of(&typed)
            .expect("previous date Undo")
            .action_selector_id,
        "status/undo"
    );
    send(&p.h, &typed, tap("status/undo"));
    assert_eq!(p.task().title, "Canvas");
}

#[test]
fn a_delayed_tag_dismissal_cannot_commit_a_partial_title() {
    let p = Page::new();
    let adding = p.send(&p.shown, tap("tag-field/open"));
    let closed = p.send(&adding, tap("tag-field/close"));
    let edit = hero(&closed).title_edit.as_ref().expect("title");
    let typing = p.type_in(&closed, edit, 1, "Pain");
    send(&p.h, &typing, tap("tag-field/close"));
    assert_eq!(p.task().title, "Paint");
    assert_eq!(p.revision(), 0);
    let more = p.type_in(&typing, edit, 2, "Painting");
    p.send(&more, tap(&edit.finish_selector_id));
    assert_eq!(p.task().title, "Painting");
    assert_eq!(p.revision(), 1);
}

#[test]
fn a_replayed_change_to_the_previous_field_cannot_commit_a_partial_title() {
    let p = Page::new();
    let edit = notes(&p.shown);
    let first = text_change(
        &edit.field.as_ref().expect("notes").selector_id,
        1,
        "Oil paint",
    );
    let typed = p.send(&p.shown, first.clone());
    let saved = p.send(&typed, tap(&edit.finish_selector_id));
    let title = hero(&saved).title_edit.as_ref().expect("title");
    let partial = p.type_in(&saved, title, 1, "Pain");
    send(&p.h, &partial, first);
    assert_eq!(p.task().title, "Paint");
    assert_eq!(p.task().description.as_deref(), Some("Oil paint"));
    assert_eq!(p.revision(), 1);
}

#[test]
fn tapping_add_tag_to_finish_a_title_keeps_its_undo() {
    let p = Page::new();
    let edit = hero(&p.shown).title_edit.as_ref().expect("title");
    let typed = p.type_in(&p.shown, edit, 1, "Canvas");
    let adding = p.send(&typed, tap("tag-field/open"));
    assert_eq!(p.task().title, "Canvas");
    assert_eq!(
        status_of(&adding)
            .expect("title updated")
            .action_selector_id,
        "status/undo"
    );
    p.send(&adding, tap("status/undo"));
    assert_eq!(p.task().title, "Paint");
    assert_eq!(p.revision(), 2);
}

#[test]
fn a_replayed_tag_change_before_tag_dismissal_cannot_commit_a_partial_title() {
    let p = Page::new();
    let adding = p.send(&p.shown, tap("tag-field/open"));
    let tag = text_change("field/tag-field", 1, "Supplies");
    let typed = p.send(&adding, tag.clone());
    let title = hero(&typed).title_edit.as_ref().expect("title");
    let partial = p.type_in(&typed, title, 1, "Pain");
    send(&p.h, &partial, tag);
    assert_eq!(p.task().title, "Paint");
    assert!(read(&p.h, &NOTE_TAGS, &p.args()).is_empty());
    assert_eq!(p.revision(), 0);
}
