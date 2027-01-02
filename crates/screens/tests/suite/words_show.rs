//! `words.show`: settings shows the 24 words again (#1047 E4, Q-1047-19). Ports
//! `WordsShowSpec`: the words are read only after the phone's owner check
//! passed, are on a secure screen only while shown, and are dropped on leaving.

use crate::words_support;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::custody::{routes, secrets};
use wire::owner_checked::Outcome as Checked;
use wire::words_show_event::Kind as K;
use wire::words_show_state::Phase;
use words_support::*;

/// The recovery key's page as a row opens it: the phone's check is already up.
fn show_phone() -> Phone {
    show_phone_on("ios")
}

fn show_phone_on(platform: &str) -> Phone {
    let mut phone = phone(routes::show(), platform);
    phone
        .shell
        .device
        .insert(secrets::LOCAL_WORDS.to_owned(), words_a().join(" "));
    phone
        .shell
        .synced
        .insert(secrets::SEED_KEY.to_owned(), "cd".repeat(64));
    phone.serve();
    phone
}

fn answer_check(phone: &mut Phone, outcome: Checked) {
    phone.driver.answer_effect(owner_checked(outcome));
    phone.serve();
}

#[test]
fn opening_raises_the_phones_check_at_once_and_draws_no_word_before_it_passed() {
    let mut phone = show_phone();
    let asked = phone.pending();
    let [wire::effect::Kind::OwnerCheck(check)] = asked.as_slice() else {
        panic!("the owner check is up: {asked:?}")
    };
    assert!(check.ask);
    assert_eq!(check.reason, "Confirm it’s you to show your recovery key.");
    let state = phone.show();
    assert_eq!(state.phase, Phase::Ask as i32);
    assert!(!state.secure && !state.finished && state.words.is_empty());
    assert_eq!(state.title, "Your recovery key");
    assert_eq!(state.primary_label, "", "nothing to press under the prompt");
    assert_eq!(state.secondary_label, "Cancel");

    phone.send_show(K::Primary(wire::WordsPrimary {}));
    assert_eq!(phone.pending().len(), 1, "one check at a time");
    phone.send_show(K::Secondary(wire::WordsSecondary {}));
    assert!(phone.show().finished);
}

#[test]
fn a_cancelled_owner_check_returns_to_the_explanation_with_why_and_the_key_to_try_again() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Cancelled);
    let state = phone.show();
    assert!(!state.finished && state.words.is_empty());
    assert_eq!(state.phase, Phase::Ask as i32);
    assert_eq!(state.title, "Your recovery key");
    assert_eq!(
        state.notice,
        "Couldn’t confirm it’s you, so your recovery key stays hidden."
    );
    assert_eq!(state.primary_label, "Show recovery key");
    assert_eq!(state.secondary_label, "Cancel");
    phone.driver.effects.clear();
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    assert!(matches!(
        phone.pending().as_slice(),
        [wire::effect::Kind::OwnerCheck(c)] if c.ask
    ));
}

#[test]
fn a_failed_owner_check_keeps_the_words_hidden_and_says_so_with_a_way_to_try_again() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Failed);
    let state = phone.show();
    assert_eq!(state.phase, Phase::Ask as i32);
    assert!(!state.finished);
    assert_eq!(state.title, "Your recovery key");
    assert_eq!(
        state.notice,
        "Couldn’t confirm it’s you, so your recovery key stays hidden."
    );
    assert_eq!(state.primary_label, "Show recovery key");
    assert_eq!(state.secondary_label, "Cancel");
    assert!(state.words.is_empty());
    // Trying again from the drawn screen asks again; passing reads the store.
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    assert!(matches!(
        phone.pending().as_slice(),
        [wire::effect::Kind::OwnerCheck(_)]
    ));
    phone.shell.refuse_listing = Some(wire::SecretStore::Device);
    answer_check(&mut phone, Checked::Succeeded);
    let unavailable = phone.show();
    assert_eq!(unavailable.phase, Phase::Ask as i32);
    assert!(unavailable.words.is_empty());
    assert!(unavailable.notice.contains("recovery key"));
    phone.shell.refuse_listing = None;
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    answer_check(&mut phone, Checked::Succeeded);
    assert_eq!(phone.show().phase, Phase::Show as i32);
}

/// Pass the phone's check and answer the read of its stores, leaving what the page asks next.
fn shown_unanswered(phone: &mut Phone) {
    phone
        .driver
        .answer_effect(owner_checked(Checked::Succeeded));
    let asked = phone.pending();
    let [wire::effect::Kind::Secrets(batch)] = asked.as_slice() else {
        panic!("only the stores are read")
    };
    let read = phone.shell.batch(batch);
    phone
        .driver
        .answer_effect(wire::effect_result::Outcome::Secrets(read));
}

#[test]
fn a_synced_key_says_where_else_it_is_once_the_store_answered_and_the_words_stay_put() {
    for (platform, said) in [
        (
            "ios",
            "Also in your Keychain. Syncs if iCloud Keychain is on.",
        ),
        (
            "android",
            "Also in this phone’s secure storage, and Google backup if on.",
        ),
    ] {
        let mut phone = show_phone_on(platform);
        shown_unanswered(&mut phone);
        let before = phone.show().clone();
        assert_eq!(before.phase, Phase::Show as i32);
        assert_eq!(before.beside_words, "", "not known yet");
        assert!(matches!(
            phone.pending().as_slice(),
            [wire::effect::Kind::SyncedProbe(_)]
        ));

        phone.serve();
        assert_eq!(
            phone.show(),
            &wire::WordsShowState {
                beside_words: said.to_owned(),
                ..before
            }
        );

        phone.driver.effects.clear();
        for kind in [
            K::SaveCopy(wire::WordsSaveCopy {}),
            K::SaveCancelled(wire::WordsSaveCancelled {}),
        ] {
            phone.driver.send(
                phone.id,
                wire::screen_event::Kind::WordsShow(wire::WordsShowEvent { kind: Some(kind) }),
            );
            assert_eq!(phone.show().beside_words, said);
            assert!(phone.pending().is_empty(), "the store is asked once");
        }
    }
}

#[test]
fn a_store_that_does_not_answer_leaves_the_words_and_says_nothing() {
    let mut phone = show_phone();
    shown_unanswered(&mut phone);
    phone.driver.answer_effect(failed(false));
    let state = phone.show();
    assert_eq!(state.phase, Phase::Show as i32);
    assert_eq!(state.words.len(), 24);
    assert_eq!(state.beside_words, "");
    assert_eq!(state.notice, "");
}

#[test]
fn a_key_on_this_phone_only_says_so_without_asking_the_store() {
    for (platform, unsaved, saved) in [
        (
            "ios",
            "Also in this iPhone’s Keychain only. Save a copy.",
            "Also in this iPhone’s Keychain only.",
        ),
        (
            "android",
            "Also in this phone’s secure storage only. Save a copy.",
            "Also in this phone’s secure storage only.",
        ),
    ] {
        for (copied, said) in [(false, unsaved), (true, saved)] {
            let mut phone = show_phone_on(platform);
            phone.shell.synced.clear();
            phone
                .shell
                .device
                .insert(secrets::LOCAL_SEED.to_owned(), "cd".repeat(64));
            if copied {
                phone
                    .shell
                    .device
                    .insert(secrets::WORDS_SAVED.to_owned(), "1".to_owned());
            }
            shown_unanswered(&mut phone);
            assert!(phone.pending().is_empty());
            assert_eq!(phone.show().beside_words, said);
        }
    }
}

#[test]
fn verified_reads_the_store_the_words_show_on_a_secure_screen_and_saved_drops_them_and_records_it()
{
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    let state = phone.show();
    assert_eq!(state.phase, Phase::Show as i32);
    assert!(state.secure);
    assert_eq!(state.words.len(), 24);
    assert_eq!(state.words[23].word, "art");
    assert_eq!(
        state.body,
        "Write these words down, in order. Anyone with them can open your vault."
    );
    let shown: Vec<(u32, &str, Vec<u32>)> = state
        .groups
        .iter()
        .map(|group| {
            (
                group.mark.as_ref().expect("a room marks each group").lit,
                group.label.as_str(),
                group.words.iter().map(|cell| cell.position).collect(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (1, "Words 1–6", (1..=6).collect()),
            (2, "Words 7–12", (7..=12).collect()),
            (4, "Words 13–18", (13..=18).collect()),
            (8, "Words 19–24", (19..=24).collect()),
        ]
    );
    let regrouped: Vec<&str> = state
        .groups
        .iter()
        .flat_map(|group| group.words.iter().map(|cell| cell.word.as_str()))
        .collect();
    let flat: Vec<&str> = state.words.iter().map(|cell| cell.word.as_str()).collect();
    assert_eq!(regrouped, flat, "the groups are the flat list, in order");
    assert!(
        state.groups[3].words[5]
            .accessibility_label
            .starts_with("Word 24"),
        "a screen reader still hears each word's place"
    );
    assert_eq!(state.primary_label, "I’ve saved it");
    assert_eq!(state.save_label, "Save a copy");
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
    // "I'VE SAVED IT": the words are dropped, the claim recorded, then it closes.
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    let state = phone.show();
    assert!(state.finished && state.words.is_empty());
    assert!(phone.shell.device.contains_key(secrets::WORDS_SAVED));
}

fn failed(cancelled: bool) -> wire::effect_result::Outcome {
    wire::effect_result::Outcome::Failed(wire::EffectFailed {
        reason: if cancelled { "cancelled" } else { "failed" }.to_owned(),
        cancelled,
        ..Default::default()
    })
}

fn saving_phone() -> Phone {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    phone.send_show(K::SaveCopy(wire::WordsSaveCopy {}));
    phone.send_show(K::SaveConfirmed(wire::WordsSaveConfirmed {}));
    phone
}

#[test]
fn a_copy_is_a_file_the_member_saves_after_one_plain_warning_and_never_a_shared_text() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    phone.send_show(K::SaveConfirmed(wire::WordsSaveConfirmed {}));
    assert!(phone.pending().is_empty(), "nothing leaves unwarned");
    phone.send_show(K::SaveCopy(wire::WordsSaveCopy {}));
    assert!(
        phone.pending().is_empty(),
        "nothing leaves before the answer"
    );
    let asked = phone.show().save_confirm.clone().expect("the warning");
    assert_eq!(asked.title, "Save your recovery key to a file?");
    assert_eq!(asked.body, "Anyone who has the file can open your backups.");
    assert_eq!(asked.confirm_label, "Save file");
    phone.send_show(K::SaveCancelled(wire::WordsSaveCancelled {}));
    assert!(phone.show().save_confirm.is_none() && phone.pending().is_empty());
    assert_eq!(phone.show().phase, Phase::Show as i32);

    phone.send_show(K::SaveCopy(wire::WordsSaveCopy {}));
    phone.send_show(K::SaveConfirmed(wire::WordsSaveConfirmed {}));
    assert!(phone.show().save_confirm.is_none());
    let effects = phone.pending();
    let [wire::effect::Kind::SaveFile(file)] = effects.as_slice() else {
        panic!("one file and nothing else")
    };
    assert_eq!(file.name, "Centraid recovery key.txt");
    assert_eq!(file.media_type, "text/plain");
    let text = String::from_utf8(file.content.clone()).expect("text");
    let numbered: Vec<String> = words_a()
        .iter()
        .enumerate()
        .map(|(at, word)| format!("{} {word}", at + 1))
        .collect();
    assert!(text.contains(&numbered.join("\n")), "the words in order");

    phone
        .driver
        .answer_effect(wire::effect_result::Outcome::Done(wire::EffectDone {}));
    phone.serve();
    let state = phone.show();
    assert!(state.finished && state.words.is_empty());
    assert!(phone.shell.device.contains_key(secrets::WORDS_SAVED));
}

#[test]
fn a_file_not_saved_claims_nothing_and_says_so_unless_the_member_cancelled() {
    let mut cancelled = saving_phone();
    cancelled.driver.answer_effect(failed(true));
    assert_eq!(cancelled.show().phase, Phase::Show as i32);
    assert_eq!(cancelled.show().notice, "");
    assert!(!cancelled.shell.device.contains_key(secrets::WORDS_SAVED));

    let mut refused = saving_phone();
    refused.driver.answer_effect(failed(false));
    assert_eq!(refused.show().phase, Phase::Show as i32);
    assert_eq!(refused.show().notice, "Couldn’t save the file. Try again.");
    assert!(!refused.shell.device.contains_key(secrets::WORDS_SAVED));
    refused.send_show(K::SaveCopy(wire::WordsSaveCopy {}));
    assert_eq!(refused.show().notice, "");
}

#[test]
fn a_file_saver_that_covers_the_app_drops_the_words_but_still_hears_whether_the_file_was_saved() {
    let leave = |phone: &mut Phone| {
        lifecycle(phone, false, 0);
        let state = phone.show();
        assert!(state.words.is_empty() && state.groups.is_empty() && !state.finished);
    };
    let mut saved = saving_phone();
    leave(&mut saved);
    saved
        .driver
        .answer_effect(wire::effect_result::Outcome::Done(wire::EffectDone {}));
    saved.serve();
    assert!(saved.show().finished);
    assert!(saved.shell.device.contains_key(secrets::WORDS_SAVED));

    let mut cancelled = saving_phone();
    leave(&mut cancelled);
    cancelled.driver.answer_effect(failed(true));
    let state = cancelled.show();
    assert_eq!(state.phase, Phase::Ask as i32);
    assert_eq!(state.primary_label, "Show recovery key");
    assert!(state.words.is_empty());
}

#[test]
fn saved_it_ends_when_the_store_refuses_the_claim() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    phone.shell.refuse_device_writes = true;
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    let state = phone.show();
    assert!(state.finished && state.words.is_empty());
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
}

#[test]
fn saved_it_ends_when_the_shell_fails_the_claim_write() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    phone.driver.send(
        phone.id,
        wire::screen_event::Kind::WordsShow(wire::WordsShowEvent {
            kind: Some(K::Primary(wire::WordsPrimary {})),
        }),
    );
    assert_eq!(phone.show().phase, Phase::Loading as i32);
    assert_eq!(phone.show().secondary_label, "Cancel");
    phone
        .driver
        .answer_effect(wire::effect_result::Outcome::Failed(wire::EffectFailed {
            reason: "failed".to_owned(),
            ..Default::default()
        }));
    phone.serve();
    assert!(phone.show().finished);
}

fn lifecycle(phone: &mut Phone, foreground: bool, owner_check_effect_id: u64) {
    phone
        .driver
        .call(wire::screen_request::Kind::Lifecycle(wire::AppLifecycle {
            foreground,
            owner_check_effect_id,
        }));
    phone.serve();
}

#[test]
fn the_system_passcode_activity_keeps_only_its_pending_check_alive() {
    let mut phone = show_phone_on("android");
    let check = phone.driver.effects[0].effect_id;
    lifecycle(&mut phone, false, check);
    assert!(!phone.show().finished && phone.show().words.is_empty());
    assert!(matches!(phone.pending().as_slice(), [wire::effect::Kind::OwnerCheck(c)] if c.ask));
    lifecycle(&mut phone, true, 0);
    answer_check(&mut phone, Checked::Succeeded);
    assert!(phone.show().secure && phone.show().words.len() == 24);
    lifecycle(&mut phone, false, check);
    assert!(phone.show().finished && phone.show().words.is_empty());
}

#[test]
fn approval_before_the_foreground_event_does_not_read_the_stores_until_return() {
    let mut phone = show_phone_on("android");
    let check = phone.driver.effects[0].effect_id;
    lifecycle(&mut phone, false, check);
    phone
        .driver
        .answer_effect(owner_checked(Checked::Succeeded));
    assert!(phone.pending().is_empty() && phone.show().words.is_empty());
    lifecycle(&mut phone, true, 0);
    assert!(phone.show().secure && phone.show().words.len() == 24);
}

#[test]
fn a_second_stop_clears_an_approval_that_arrived_before_the_foreground_event() {
    let mut phone = show_phone_on("android");
    let check = phone.driver.effects[0].effect_id;
    lifecycle(&mut phone, false, check);
    answer_check(&mut phone, Checked::Succeeded);
    lifecycle(&mut phone, false, 0);
    lifecycle(&mut phone, true, 0);
    assert!(phone.show().finished && phone.show().words.is_empty());
}

#[test]
fn cancelling_the_system_passcode_returns_to_retry_and_rejects_the_old_check() {
    let mut phone = show_phone_on("android");
    let first = phone.driver.effects[0].effect_id;
    lifecycle(&mut phone, false, first);
    lifecycle(&mut phone, true, 0);
    answer_check(&mut phone, Checked::Cancelled);
    assert!(!phone.show().finished && phone.show().words.is_empty());
    assert!(!phone.show().notice.is_empty());
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    let second = phone.driver.effects[0].effect_id;
    assert_ne!(first, second);
    phone.driver.send(
        phone.id,
        wire::screen_event::Kind::EffectResult(wire::EffectResult {
            effect_id: first,
            outcome: Some(owner_checked(Checked::Succeeded)),
        }),
    );
    phone.serve();
    assert!(phone.show().words.is_empty());
    lifecycle(&mut phone, false, second);
    lifecycle(&mut phone, true, 0);
    answer_check(&mut phone, Checked::Succeeded);
    assert!(phone.show().secure && phone.show().words.len() == 24);
}

#[test]
fn a_real_stop_or_someone_elses_handoff_still_cancels_a_pending_check() {
    for different_prompt in [false, true] {
        let mut phone = show_phone_on("android");
        let check = phone.driver.effects[0].effect_id;
        lifecycle(
            &mut phone,
            false,
            if different_prompt { check + 1 } else { 0 },
        );
        assert!(phone.show().finished && phone.show().words.is_empty());
        assert!(
            phone
                .pending()
                .iter()
                .any(|k| matches!(k, wire::effect::Kind::OwnerCheck(c) if c.cancel))
        );
        lifecycle(&mut phone, true, 0);
        answer_check(&mut phone, Checked::Succeeded);
        assert!(phone.show().finished && phone.show().words.is_empty());
    }
}

#[test]
fn leaving_the_foreground_or_swiping_away_drops_the_words() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Succeeded);
    lifecycle(&mut phone, false, 0);
    assert!(phone.show().finished && phone.show().words.is_empty());

    let mut swiped = show_phone();
    answer_check(&mut swiped, Checked::Succeeded);
    swiped.send_show(K::Dismissed(wire::WordsDismissed {}));
    assert!(swiped.show().finished && swiped.show().words.is_empty());
}

#[test]
fn no_words_here_a_synced_seed_says_where_they_are_and_no_seed_says_to_make_or_restore() {
    let mut synced = show_phone();
    synced.shell.device.remove(secrets::LOCAL_WORDS);
    answer_check(&mut synced, Checked::Succeeded);
    let state = synced.show();
    assert_eq!(state.phase, Phase::NoneHere as i32);
    assert_eq!(state.title, "No recovery key on this phone");
    assert!(
        state
            .body
            .starts_with("This phone has the key but not its words.")
    );
    assert!(state.words.is_empty());
    assert_eq!(state.beside_words, "");
    assert_eq!(state.primary_label, "Done");

    let mut bare = show_phone();
    bare.shell.device.remove(secrets::LOCAL_WORDS);
    bare.shell.synced.clear();
    answer_check(&mut bare, Checked::Succeeded);
    assert_eq!(
        bare.show().body,
        "This phone has no recovery key yet. Make a vault or restore one first."
    );
}

#[test]
fn the_vault_in_front_on_its_own_words_shows_and_saves_its_own() {
    let mut phone = show_phone();
    let id = "0123456789abcdef";
    phone.shell.device.insert(
        format!("{}v-family", secrets::OWN_VAULT_PREFIX),
        id.to_owned(),
    );
    phone.shell.device.insert(
        format!("{}{id}", secrets::LOCAL_OWN_SEED_PREFIX),
        "ee".repeat(64),
    );
    phone
        .shell
        .device
        .insert(secrets::LOCAL_OWN_INDEX.to_owned(), format!("{id}\tFamily"));
    phone.shell.device.insert(
        format!("{}{id}", secrets::LOCAL_OWN_WORDS_PREFIX),
        words_b().join(" "),
    );
    phone.keeper.set_foreground("v-family", "Family");
    answer_check(&mut phone, Checked::Succeeded);
    let state = phone.show();
    assert_eq!(state.title, "Your recovery key");
    assert_eq!(state.words[0].word, "zoo");
    assert_eq!(
        state.beside_words, "Also in this iPhone’s Keychain only. Save a copy.",
        "its own key, not the member's synced one"
    );
    assert_eq!(state.primary_label, "I’ve saved it");
    phone.send_show(K::Primary(wire::WordsPrimary {}));
    assert!(phone.show().finished);
    // A VAULT'S OWN KEY claims nothing about the member's.
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
    assert!(phone.secrets.saved_for(Some(id)));
    assert!(!phone.secrets.saved_for(None));

    // A VAULT ON THE MEMBER'S WORDS in front shows the member's.
    let mut member = show_phone();
    member.keeper.set_foreground("v-main", "My vault");
    answer_check(&mut member, Checked::Succeeded);
    assert_eq!(member.show().words[0].word, "abandon");
}

#[test]
fn a_phone_with_no_passcode_does_not_show_the_recovery_key() {
    let mut phone = show_phone();
    answer_check(&mut phone, Checked::Unavailable);
    let state = phone.show();
    assert_eq!(state.phase, Phase::Ask as i32);
    assert!(state.words.is_empty() && !state.finished);
    assert_eq!(
        state.notice,
        "Set a passcode on this phone to see your recovery key."
    );
}

#[test]
fn leaving_with_the_prompt_up_takes_the_prompt_down() {
    let mut phone = show_phone();
    phone
        .driver
        .send(phone.id, wire::screen_event::Kind::Left(wire::Left {}));
    phone.serve();
    assert!(
        phone
            .pending()
            .iter()
            .any(|k| matches!(k, wire::effect::Kind::OwnerCheck(c) if c.cancel))
    );
}
