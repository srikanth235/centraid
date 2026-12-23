use crate::strings::{Locale, fill, shared as words};

type Word = fn(Locale) -> String;

const EN: Locale = Locale::En;

const PAGES: &[(&str, Word)] = &[
    ("calendar/calendar/", words::load_this_calendar),
    ("calendar/event/", words::load_this_event),
    ("calendar/calendars", words::load_calendars),
    ("calendar/reminders", words::load_reminders),
    ("calendar", words::load_calendar),
    ("chat/concept/", words::load_this_word),
    ("chat/concepts", words::load_words),
    ("chat/settings", words::load_settings),
    ("chat/threads", words::load_chats),
    ("chat/", words::load_this_chat),
    ("chat", words::load_chats),
    ("docs/doc/", words::load_this_document),
    ("docs/folder/", words::load_this_folder),
    ("docs/folders", words::load_folders),
    ("docs", words::load_documents),
    ("health/kind/", words::load_this_workout_kind),
    ("health/kinds", words::load_workout_kinds),
    ("health/reading/", words::load_this_reading),
    ("health/workout/", words::load_this_workout),
    ("health/workouts", words::load_workouts),
    ("health", words::load_health),
    ("home", words::load_home),
    ("locker/item/", words::load_this_item),
    ("locker", words::load_locker_items),
    ("money/account/", words::load_this_account),
    ("money/accounts", words::load_accounts),
    ("money/budgets", words::load_budgets),
    ("money/categories", words::load_categories),
    ("money/category/", words::load_this_category),
    ("money/recurring", words::load_payments),
    ("money/rule/", words::load_this_rule),
    ("money/rules", words::load_rules),
    ("money/txn/", words::load_this_transaction),
    ("money", words::load_transactions),
    ("notes/journal", words::load_journal),
    ("notes/note/", words::load_this_note),
    ("notes/notebook/", words::load_this_notebook),
    ("notes/notebooks", words::load_notebooks),
    ("notes/tag/", words::load_this_tag),
    ("notes/tags", words::load_tags),
    ("notes", words::load_notes),
    ("people/list/", words::load_this_list),
    ("people/lists", words::load_lists),
    ("people", words::load_people),
    ("person/", words::load_this_person),
    ("photos/album/", words::load_this_album),
    ("photos/collections", words::load_albums),
    ("photos/photo/", words::load_this_photo),
    ("photos/place/", words::load_this_place),
    ("photos/places", words::load_places),
    ("photos", words::load_photos),
    ("reminders/list/", words::load_this_list),
    ("reminders/task/", words::load_this_reminder),
    ("reminders", words::load_reminders),
    ("search", words::load_search),
    ("settings", words::load_settings),
];

pub(super) fn sentence(key: &str, said: &str) -> String {
    if said != words::read_failed(EN) {
        let again = format!(" {}.", words::kit_retry(EN));
        return said.strip_suffix(&again).unwrap_or(said).to_owned();
    }
    let thing = if key.split('/').any(|part| part == "trash") {
        words::load_trash
    } else if key.split('/').any(|part| part == "versions") {
        words::load_history
    } else {
        PAGES
            .iter()
            .find(|(page, _)| {
                key.strip_prefix(page).is_some_and(|rest| {
                    page.ends_with('/') || rest.is_empty() || rest.starts_with('/')
                })
            })
            .map_or(words::load_page as Word, |(_, thing)| *thing)
    };
    fill(&words::load_failed(EN), &[("thing", &thing(EN))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_did_not_load_names_what_is_missing() {
        let said = words::read_failed(EN);
        for (key, want) in [
            ("notes", "Couldn’t load your notes."),
            ("notes/note/0192", "Couldn’t load this note."),
            ("notes/note/0192/versions", "Couldn’t load the history."),
            ("notes/trash", "Couldn’t load your trash."),
            ("photos/shelf/starred", "Couldn’t load your photos."),
            ("person/0192/edit", "Couldn’t load this person."),
            ("money/accounts", "Couldn’t load your accounts."),
            ("elsewhere", "Couldn’t load this page."),
        ] {
            assert_eq!(sentence(key, &said), want, "{key}");
        }
    }

    #[test]
    fn a_failed_page_never_says_the_words_of_its_own_key() {
        assert_eq!(
            sentence("locker", &crate::strings::locker::open_failed(EN)),
            "Couldn’t open Locker."
        );
        assert_eq!(
            sentence("notes", "This note is gone."),
            "This note is gone."
        );
    }
}
