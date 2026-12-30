//! Files on a Locker item (#1301): kept sealed, opened from memory on the item's page alone, and found
//! nowhere else.

use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::state::SessionState;
use centraid_assist::turn::VaultDoor as _;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::{rusqlite, testdoor};
use serde_json::json;
use wire::shell_effect::Kind as Ask;
use wire::shell_effect_result::Outcome;

use super::room_support::*;
use super::search_rows::searched;

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const NAME: &str = "Quillmark scan.pdf";
const PDF: &[u8] = b"%PDF-1.7 zephyrine made-up words that stay inside Locker";

struct Phone {
    dir: tempfile::TempDir,
    picks: tempfile::TempDir,
    handle: Handle,
}

impl Phone {
    fn new(ids: &str) -> Self {
        Self::with(ids, false)
    }

    fn with(ids: &str, reprompt: bool) -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = phone(dir.path(), ids);
        handle
            .open_own_bytes(dir.path().join("vault.bytes"))
            .expect("the byte store opens");
        handle.locker_unlock().expect("unlock");
        command(
            &handle,
            "locker.add_item",
            json!({ "item_id": ITEM, "type": "passport", "title": "Passport", "reprompt": reprompt }),
            "item",
        );
        Self {
            dir,
            picks: tempfile::tempdir().expect("a directory"),
            handle,
        }
    }

    fn page(&self) -> wire::RoomShown {
        open(&self.handle, &format!("locker/item/{ITEM}"), true)
    }

    fn sheet(&self, page: &wire::RoomShown) -> wire::RoomShown {
        let sheet = first(tap(&self.handle, page.instance, "file/add"));
        assert_eq!(key_of(&sheet), format!("import/locker-file/{ITEM}"));
        sheet
    }

    fn copy(&self, bytes: &[u8]) -> PathBuf {
        let path = self.picks.path().join("picked");
        std::fs::write(&path, bytes).expect("a copy");
        path
    }

    fn pick(&self, sheet: &wire::RoomShown, path: &Path, name: &str) -> wire::RoomResponse {
        self.pick_from("file", sheet, path, name)
    }

    fn pick_from(
        &self,
        from: &str,
        sheet: &wire::RoomShown,
        path: &Path,
        name: &str,
    ) -> wire::RoomResponse {
        let asked = tap(&self.handle, sheet.instance, &format!("add/{from}"));
        let effect = asked.effects.first().expect("a picker");
        assert!(match &effect.kind {
            Some(Ask::PickFile(pick)) => pick.temporary && !pick.multiple,
            Some(Ask::PickPhoto(pick)) => pick.temporary && !pick.multiple,
            Some(Ask::ScanDocument(scan)) => scan.temporary,
            _ => false,
        });
        effect_answer(
            &self.handle,
            sheet.instance,
            effect.effect_id,
            Outcome::Picked(wire::ShellPicked {
                items: vec![wire::ShellPickedItem {
                    path: path.to_str().expect("a path").to_owned(),
                    name: name.to_owned(),
                    media_type: "application/octet-stream".to_owned(),
                    ..Default::default()
                }],
            }),
        )
    }

    fn add(&self, bytes: &[u8], name: &str) -> wire::RoomResponse {
        let page = self.page();
        let sheet = self.sheet(&page);
        let path = self.copy(bytes);
        let answer = self.pick(&sheet, &path, name);
        assert!(!path.exists(), "the copy is gone");
        answer
    }

    fn files(&self) -> Vec<String> {
        self.read(testdoor::locker_files)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    fn blob(&self) -> String {
        self.read(testdoor::locker_files).remove(0).1
    }

    fn read<T>(&self, read: fn(&rusqlite::Connection) -> T) -> T {
        self.handle
            .with_vault(|vault| Ok(vault.read(|connection| Ok(read(connection)))?))
            .expect("reads")
    }
}

fn sealed_file(response: &wire::RoomResponse) -> Option<(u64, wire::ShellShowSealedFile)> {
    response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(Ask::ShowSealedFile(file)) => Some((effect.effect_id, file.clone())),
            _ => None,
        })
}

fn said(response: &wire::RoomResponse) -> String {
    response
        .shown
        .iter()
        .filter_map(|shown| status_of(shown))
        .map(|status| status.sentence.clone())
        .collect()
}

fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn a_scan_and_a_new_photo_are_called_by_what_they_are() {
    let phone = Phone::new("files-named");
    for (from, called) in [("scan", "Scan"), ("camera", "Photo")] {
        let page = phone.page();
        let sheet = phone.sheet(&page);
        phone.pick_from(from, &sheet, &phone.copy(PDF), "0B9F-made-up-name.jpg");
        let page = text(&phone.page());
        assert!(page.contains(called), "{page}");
        assert!(!page.contains("made-up-name"), "{page}");
    }
}

#[test]
fn a_photo_the_picker_only_numbers_is_called_a_photo_and_a_document_keeps_its_number() {
    let phone = Phone::new("files-numbered");
    for (from, name, called) in [("photo", "19.jpg", "Photo"), ("file", "2024.pdf", "2024")] {
        let sheet = phone.sheet(&phone.page());
        phone.pick_from(from, &sheet, &phone.copy(PDF), name);
        let page = text(&phone.page());
        assert!(page.contains(called), "{page}");
        assert!(!page.contains("\"19\""), "{page}");
    }
}

#[test]
fn a_file_is_kept_sealed_and_opens_from_memory_on_its_item() {
    let phone = Phone::new("files-kept");
    let added = phone.add(PDF, NAME);
    assert_eq!(said(&added), "File added.");
    let page = shown_at(&added, &format!("locker/item/{ITEM}"));
    let drawn = text(&page);
    assert!(
        drawn.contains("Quillmark scan") && drawn.contains("PDF"),
        "{drawn}"
    );
    assert!(
        drawn.contains("never show in Docs, Photos or search"),
        "{drawn}"
    );

    let id = phone.files().remove(0);
    let (effect, file) =
        sealed_file(&tap(&phone.handle, page.instance, &format!("file/{id}"))).expect("the file");
    assert_eq!(file.data, PDF);
    assert_eq!(file.name, "Quillmark scan");
    assert_eq!(file.media_type, "application/pdf");
    assert_eq!(file.kind, wire::ShellPreviewKind::Pdf as i32);
    assert!(!format!("{file:?}").contains("Quillmark"));
    let closed = effect_answer(
        &phone.handle,
        page.instance,
        effect,
        Outcome::PreviewClosed(wire::ShellPreviewClosed::default()),
    );
    assert_eq!(said(&closed), said(&added));
}

#[test]
fn a_file_is_nowhere_but_on_its_item() {
    let phone = Phone::new("files-absent");
    let handle = &phone.handle;
    command(
        handle,
        "note.create",
        json!({ "title": "Quillmark ledger", "body": "made up", "format": "plain" }),
        "note",
    );
    phone.add(PDF, NAME);
    handle.locker_lock().expect("locks");
    handle.locker_unlock().expect("unlocks");

    let id = phone.files().remove(0);
    let blob = phone.blob();
    let hidden = |page: &str, drawn: &str| {
        for piece in ["scan", "zephyrine", &id, &blob, "Protected file"] {
            assert!(!drawn.contains(piece), "{page} shows {piece}: {drawn}");
        }
    };
    for page in [
        "home",
        "docs",
        "docs/folders",
        "docs/starred",
        "docs/trash",
        "photos",
        "photos/trash",
        "chat",
        "chat/threads",
        "locker",
        "locker/type/codes",
    ] {
        hidden(page, &text(&open(handle, page, true)));
    }
    for page in ["home", "docs", "photos", "notes", "locker"] {
        for words in ["Quillmark", "zephyrine"] {
            let drawn = searched(handle, page, words);
            hidden(page, &drawn.replace(words, ""));
            assert!(!drawn.contains("Passport"), "{page}: {drawn}");
        }
    }
    assert!(searched(handle, "home", "Quillmark").contains("Quillmark ledger"));
    let (found, _) = handle
        .assist_door()
        .grounding("find Quillmark", &SessionState::default())
        .expect("grounds");
    assert!(found.iter().any(|hit| hit.title == "Quillmark ledger"));
    assert!(
        found
            .iter()
            .all(|hit| hit.entity_id != ITEM && !hit.title.contains("scan"))
    );

    assert_eq!(phone.read(testdoor::documents_photos_and_derivatives), 0);
    let mut kept = Vec::new();
    files_under(phone.dir.path(), &mut kept);
    assert!(kept.len() > 1);
    for path in kept {
        let bytes = std::fs::read(&path).expect("a file");
        for piece in ["Quillmark scan", "zephyrine", "%PDF"] {
            assert!(
                !bytes.windows(piece.len()).any(|at| at == piece.as_bytes()),
                "{piece} is in {}",
                path.display()
            );
        }
    }
    assert_eq!(
        std::fs::read_dir(phone.picks.path())
            .expect("picks")
            .count(),
        0
    );
}

#[test]
fn a_file_can_be_renamed_and_removed_and_brought_back() {
    let phone = Phone::new("files-renamed");
    let handle = &phone.handle;
    phone.add(PDF, NAME);
    let id = phone.files().remove(0);
    let blob = phone.blob();
    let page = phone.page();
    let sheet = first(tap(handle, page.instance, &format!("file/{id}/rename")));
    assert!(sheet.room.as_ref().expect("a room").secure);
    assert!(text(&sheet).contains("Quillmark scan"));
    change_text(handle, sheet.instance, "field/name", "  ");
    let empty = first(tap(handle, sheet.instance, "form/save"));
    assert!(text(&empty).contains("Enter a name."));
    change_text_seq(handle, sheet.instance, "field/name", 2, "Old visa");
    let renamed = tap(handle, sheet.instance, "form/save");
    let page = shown_at(&renamed, &format!("locker/item/{ITEM}"));
    assert!(text(&page).contains("Old visa"));
    assert_eq!(phone.blob(), blob, "the bytes are the same");

    let removed = first(tap(handle, page.instance, &format!("file/{id}/remove")));
    assert!(!text(&removed).contains("Old visa"));
    assert!(phone.files().is_empty());
    let undo = &status_of(&removed).expect("Undo").action_selector_id;
    let back = first(tap(handle, removed.instance, undo));
    assert!(text(&back).contains("Old visa"), "{}", text(&back));
    let shown = tap(handle, back.instance, &format!("file/{id}"));
    assert_eq!(sealed_file(&shown).expect("the file").1.data, PDF);
}

#[test]
fn what_locker_cannot_keep_is_refused_in_words_and_leaves_nothing() {
    let phone = Phone::new("files-refused");
    let too_large = vec![b'a'; 20_000_001];
    for (bytes, name, why) in [
        (
            too_large.as_slice(),
            "notes.txt",
            "A file in Locker can be up to 20 MB.",
        ),
        (b"", "notes.txt", "There is nothing in that file."),
        (
            b"PK\x03\x04made-up",
            "made.zip",
            "Locker keeps photos, PDFs and text files.",
        ),
        (
            b"<html><script>x</script>",
            "page.html",
            "Locker keeps photos, PDFs and text files.",
        ),
    ] {
        assert_eq!(said(&phone.add(bytes, name)), why, "{name}");
        assert!(phone.files().is_empty());
    }
    assert_eq!(
        said(&phone.add(&too_large[1..], "notes.txt")),
        "File added."
    );
}

#[test]
fn a_file_chosen_while_locker_locked_waits_for_the_owner() {
    let phone = Phone::new("files-locked");
    let handle = &phone.handle;
    for (owner, kept) in [(cancelled(), 0), (refused(), 0), (passed(), 1)] {
        handle.locker_unlock().expect("unlocks");
        open(handle, "locker", true);
        let page = open(handle, &format!("locker/item/{ITEM}"), false);
        let sheet = phone.sheet(&page);
        assert!(!text(&sheet).contains("Passport"));
        let asked = tap(handle, sheet.instance, "add/photo");
        let effect = asked.effects.first().expect("a picker").effect_id;
        background(handle);
        foreground(handle);
        assert!(!handle.locker_unlocked());
        let path = phone.copy(PDF);
        let waiting = effect_answer(
            handle,
            sheet.instance,
            effect,
            Outcome::Picked(wire::ShellPicked {
                items: vec![wire::ShellPickedItem {
                    path: path.to_str().expect("a path").to_owned(),
                    name: NAME.to_owned(),
                    ..Default::default()
                }],
            }),
        );
        let check = owner_prompt(&waiting).expect("the owner is asked");
        assert!(phone.files().is_empty());
        let answer = owner_answer(handle, sheet.instance, check, owner);
        assert!(!path.exists(), "the copy is gone");
        if kept > 0 {
            assert_eq!(said(&answer), "File added.");
            let item = shown_at(&answer, key_of(&page));
            assert!(text(&item).contains("Passport"));
            assert!(text(&item).contains("back \"Locker\""));
        }
        assert_eq!(phone.files().len(), kept);
    }
}

#[test]
fn an_item_that_asks_each_time_asks_before_each_opening() {
    let phone = Phone::with("files-reprompt", true);
    phone.add(PDF, NAME);
    let id = phone.files().remove(0);
    let page = phone.page();
    for (owner, opens) in [(refused(), false), (passed(), true), (cancelled(), false)] {
        let asked = tap(&phone.handle, page.instance, &format!("file/{id}"));
        assert!(sealed_file(&asked).is_none());
        let check = owner_prompt(&asked).expect("the owner is asked");
        let answer = owner_answer(&phone.handle, page.instance, check, owner);
        assert_eq!(sealed_file(&answer).is_some(), opens);
    }
}

#[test]
fn a_file_that_is_damaged_or_not_here_says_so_and_shows_nothing() {
    let phone = Phone::new("files-damaged");
    phone.add(PDF, NAME);
    let id = phone.files().remove(0);
    let page = phone.page();
    let row = format!("file/{id}");
    let blob = phone.blob();
    let path = phone
        .handle
        .with_vault(|vault| Ok(vault.blobs().expect("a store").path_of(&blob)))
        .expect("the store")
        .expect("reads")
        .expect("the bytes");
    let mut bytes = std::fs::read(&path).expect("sealed bytes");
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, &bytes).expect("damaged");
    let damaged = tap(&phone.handle, page.instance, &row);
    assert!(sealed_file(&damaged).is_none());
    assert_eq!(
        said(&damaged),
        "Couldn’t open this file. It may be damaged."
    );
    std::fs::remove_file(&path).expect("gone");
    let missing = tap(&phone.handle, page.instance, &row);
    assert!(sealed_file(&missing).is_none());
    assert_eq!(
        said(&missing),
        "This file has not come back to this phone yet."
    );
}

#[test]
fn an_item_holds_no_more_files_than_its_page_can_open() {
    let phone = Phone::new("files-many");
    for _ in 0..50 {
        assert_eq!(said(&phone.add(b"made up", "a.txt")), "File added.");
    }
    assert_eq!(
        said(&phone.add(b"made up", "a.txt")),
        "One item can hold up to 50 files."
    );
    assert_eq!(phone.files().len(), 50);
}
