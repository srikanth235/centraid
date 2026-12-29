//! Attach a shell-picked, core-staged file to the item whose detail page opened the picker.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity::{self, AttachmentRow};
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::screen::{Build, Event, Input, Nav, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::effect_reason;
use crate::kit::permission;
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "attachment:pick:";

const PREVIEWED: &str = "previewed";
const PREVIEWED_DOCUMENT: &str = "previewed-document:";
const PLAY_DOCUMENT: &str = "play-document:";

pub(super) fn playable(media_type: &str, name: &str) -> bool {
    matches!(
        preview_kind(media_type, name),
        wire::ShellPreviewKind::Audio | wire::ShellPreviewKind::Video
    )
}

pub(super) fn play_document(id: &str) -> Handler {
    Handler::Tag(format!("{PLAY_DOCUMENT}{id}"))
}

pub(super) fn handle_preview(e: &Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    if tag == PREVIEWED {
        return Some(previewed(input));
    }
    if let Some(id) = tag.strip_prefix(PREVIEWED_DOCUMENT) {
        return Some(match super::export::effect_outcome(input) {
            Some(wire::shell_effect_result::Outcome::PreviewClosed(result))
                if result.open_details =>
            {
                Outcome::push(&format!("docs/doc/{id}"))
            }
            _ => previewed(input),
        });
    }
    let id = tag.strip_prefix(PLAY_DOCUMENT)?;
    if e.ui.search_open() {
        let _ = super::search_view::remember(e.door, e.ui);
    }
    Some(super::docs::preview_doc(e, id, true))
}

fn preview_kind(media_type: &str, name: &str) -> wire::ShellPreviewKind {
    use super::doc_kind::{self, Kind};
    use wire::ShellPreviewKind as Preview;

    let bare = media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let extension = name
        .trim()
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if matches!(
        extension.as_deref(),
        Some("m3u" | "m3u8" | "mpd" | "pls" | "xspf" | "asx")
    ) || matches!(
        bare.as_str(),
        "application/dash+xml" | "application/xspf+xml" | "audio/x-scpls" | "video/x-ms-asf-plugin"
    ) || bare.ends_with("mpegurl")
    {
        return Preview::Unsupported;
    }

    match bare.as_str() {
        "application/pdf" => Preview::Pdf,
        "application/ogg" => Preview::Audio,
        "application/mp4" => Preview::Video,
        t if t.starts_with("image/") => Preview::Image,
        t if t.starts_with("text/") => Preview::Text,
        "" | "application/octet-stream" | "binary/octet-stream" => {
            match doc_kind::kind_of("", name.trim()) {
                Kind::Audio => Preview::Audio,
                Kind::Video => Preview::Video,
                Kind::Pdf => Preview::Pdf,
                _ => Preview::Unspecified,
            }
        }
        t if t.starts_with("audio/") => Preview::Audio,
        t if t.starts_with("video/") => Preview::Video,
        _ => Preview::Unspecified,
    }
}

pub(super) fn original_path(
    door: &dyn super::door::Door,
    reference: wire::ContentRef,
) -> Option<String> {
    let located = door.call(&wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs: vec![reference],
        })),
    });
    match located.map(|response| response.kind) {
        Ok(Some(wire::response::Kind::ContentUrls(urls))) => urls
            .urls
            .into_iter()
            .next()
            .filter(|url| url.source == wire::ContentSource::Store as i32)
            .and_then(|url| url.path)
            .filter(|path| !path.is_empty()),
        _ => None,
    }
}

/// Ask the shell to open only the original bytes held by this vault.
pub(super) fn preview_file(
    e: &Event<'_>,
    reference: wire::ContentRef,
    name: String,
    media_type: String,
    play_on_open: bool,
) -> Option<Outcome> {
    let tag = if play_on_open && reference.owner_type == "document" {
        format!("{PREVIEWED_DOCUMENT}{}", reference.owner_id)
    } else {
        PREVIEWED.to_owned()
    };
    let path = original_path(e.door, reference)?;
    Some(Outcome::effect(
        &tag,
        wire::shell_effect::Kind::PreviewFile(wire::ShellPreviewFile {
            kind: preview_kind(&media_type, &name) as i32,
            path,
            name,
            media_type,
            play_on_open,
        }),
    ))
}

fn previewed(input: &Input) -> Outcome {
    match super::export::effect_outcome(input) {
        Some(wire::shell_effect_result::Outcome::Failed(failed)) if !failed.cancelled => {
            Outcome::refuse(&shared::preview_unavailable(EN))
        }
        _ => Outcome::default(),
    }
}

/// The tag an edited copy of `home` comes back under, however the shell made it.
#[must_use]
pub fn edited_tag(home: &str) -> String {
    format!("{PREFIX}edited:{home}")
}

/// Asks the phone for a file. `kind` is what comes back in the tag; its last word picks the picker, so a
/// note's own `note-photo` opens the photos like `photo` does.
pub fn ask(kind: &str, home: &str) -> Outcome {
    let suffix = format!("{kind}:{home}");
    match kind.rsplit('-').next().unwrap_or(kind) {
        "scan" => Outcome::effect(
            &format!("{PREFIX}{suffix}"),
            wire::shell_effect::Kind::ScanDocument(wire::ShellScanDocument {}),
        ),
        "photo" | "edited" | "camera" => Outcome::effect(
            &format!("{PREFIX}{suffix}"),
            wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto {
                camera: kind == "camera",
                ..Default::default()
            }),
        ),
        "picture" => Outcome::effect(
            &format!("{PREFIX}{suffix}"),
            wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                types: vec!["image/*".to_owned(), "video/*".to_owned()],
                multiple: false,
                temporary: false,
            }),
        ),
        _ => Outcome::effect(
            &format!("{PREFIX}{suffix}"),
            wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                types: Vec::new(),
                multiple: false,
                temporary: false,
            }),
        ),
    }
}

pub fn handle(e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    let suffix = tag.strip_prefix(PREFIX)?;
    let Some((kind, home)) = suffix.split_once(':') else {
        return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
    };
    let Input::Effect(result) = input else {
        return Some(Outcome::default());
    };
    let Some(outcome) = result.outcome.as_ref() else {
        return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
    };
    match outcome {
        wire::shell_effect_result::Outcome::Failed(failed) if failed.cancelled => {
            Some(Outcome::default())
        }
        wire::shell_effect_result::Outcome::Failed(failed)
            if ["camera", "scan"].contains(&kind.rsplit('-').next().unwrap_or(kind))
                && [effect_reason::DENIED, effect_reason::UNAVAILABLE]
                    .contains(&failed.reason.as_str()) =>
        {
            let state = if failed.reason == effect_reason::DENIED {
                permission::State::Refused
            } else {
                permission::State::Restricted
            };
            Some(Outcome::refuse(&permission::says(
                EN,
                permission::Resource::Camera,
                state,
            )))
        }
        wire::shell_effect_result::Outcome::Picked(picked) => {
            let Some(item) = picked.items.first() else {
                return Some(Outcome::default());
            };
            let Some(staged) = item.stage_handle.as_ref() else {
                return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
            };
            let blob = staged.content_hash.as_str();
            let media_type = item.media_type.trim();
            if !valid_hash(blob) || media_type.is_empty() || media_type.len() > 128 {
                return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
            }
            let size = i64::try_from(staged.byte_size).ok();
            let Some(size) = size else {
                return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
            };
            let title = display_name(&item.name);
            if kind.starts_with("note-") {
                let act = Act::new(
                    "note.asset_add",
                    json!({
                        "id": home,
                        "blob": blob,
                        "name": title,
                        "media_type": media_type,
                    }),
                );
                return Some(match e.door.act(&act) {
                    Ok(done) => Outcome::done(&done.sentence, done.undo),
                    Err(refused) => Outcome::refuse(&refused.0),
                });
            }
            let Some((command, arrived_via)) = content_route(kind, media_type, &title) else {
                return Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
            };
            let mut input = json!({
                "arrived_label": title,
                "arrived_via": arrived_via,
                "blob": blob,
                "media_type": media_type,
                "size": size,
            });
            if !home.is_empty() && kind == "edited" {
                input["edited_from"] = json!(home);
            } else if !home.is_empty() {
                input[place_in(e, home, command)] = json!(home);
                input["title"] = json!(title);
            } else if kind == "picture" {
                input["title"] = json!(
                    title
                        .rsplit_once('.')
                        .map_or(title.as_str(), |(name, _)| name)
                );
            } else if kind != "camera" {
                input["title"] = json!(title);
            }
            if command == "photo.add" && kind == "scan" {
                input["form"] = json!("scan");
            }
            let act = Act::new(command, input);
            Some(match e.door.act(&act) {
                Ok(done) => {
                    // Identical edits can resolve to an existing photo, even one in Trash
                    // after Undo. Keep the editor and the vault's explanation in that case.
                    if kind == "edited"
                        && done
                            .output
                            .as_ref()
                            .is_some_and(|out| out["deduped"] == true)
                    {
                        return Some(Outcome::refuse(&done.sentence));
                    }
                    let made = done.output.as_ref().and_then(|out| out["id"].as_str());
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    if kind == "edited"
                        && let Some(made) = made
                    {
                        out.nav = Nav::SwapCreated(format!("photos/photo/{made}"));
                    }
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            })
        }
        _ => Some(Outcome::refuse(&shared::attachment_unavailable(EN))),
    }
}

fn place_in(e: &Event<'_>, item: &str, command: &str) -> &'static str {
    let file = command.trim_end_matches(".add");
    let homes = centraid_domain::KINDS
        .iter()
        .find(|decl| decl.id == file)
        .map_or(&[][..], |decl| decl.home.sits_in);
    let kind = e.door.reader().ok().and_then(|reader| {
        let answer = reader
            .run(&entity::META_BY_ID, &Args::new().text("id", item))
            .ok()?;
        answer.rows.into_iter().next().map(|meta| meta.kind)
    });
    match kind {
        Some(kind) if !homes.contains(&kind.as_str()) => "attach_to",
        _ => "home",
    }
}

fn content_route(kind: &str, media_type: &str, name: &str) -> Option<(&'static str, &'static str)> {
    use centraid_vault::commands::photo::Form;
    match (kind, Form::of(media_type)) {
        ("photo" | "edited" | "camera" | "picture", Some(Form::Photo)) => {
            Some(("photo.add", "picker"))
        }
        ("picture", Some(Form::Video))
            if preview_kind(media_type, name) == wire::ShellPreviewKind::Video =>
        {
            Some(("photo.add", "picker"))
        }
        ("scan", Some(Form::Photo)) => Some(("photo.add", "scan")),
        ("scan", _) => Some(("document.add", "scan")),
        ("file", _) => Some(("document.add", "upload")),
        _ => None,
    }
}

#[must_use]
pub fn item(sel: &mut Sel, att: &AttachmentRow, handler: Handler, hue: &str) -> wire::RoomRow {
    let photo = att.kind == "photo";
    let format = super::doc_kind::kind_of(&att.media_type, &att.title);
    let kind = if photo && format != super::doc_kind::Kind::Video {
        shared::footer_photo(EN)
    } else {
        format.name(EN)
    };
    let meta = super::docs::sized(&kind, att.size.unwrap_or_default());
    let name = if photo {
        att.title.as_str()
    } else {
        super::doc_kind::name_of(&att.title)
    };
    let mark = if photo {
        blocks::thumb_mark(&att.id, &att.title, hue)
    } else {
        blocks::glyph_mark("FileText", hue)
    };
    blocks::row(sel, &format!("att/{}", att.id), name, handler)
        .meta(&meta)
        .mark(mark)
        .build()
}

#[must_use]
pub fn add_menu(b: &mut Build<'_>) -> wire::RoomMenu {
    let camera = b.door.has_camera();
    add_choices(&mut b.sel, camera)
}

fn add_choices(sel: &mut Sel, camera: bool) -> wire::RoomMenu {
    let item = |sel: &mut Sel, kind: &str, label: String, icon: &str| wire::RoomMenuItem {
        icon: icon.to_owned(),
        ..blocks::menu_item(
            sel,
            &format!("attach/add/{kind}"),
            &label,
            Handler::Tag(format!("attach:{kind}")),
        )
    };
    let mut picks = vec![item(sel, "photo", shared::footer_add_photo(EN), "Image")];
    if camera {
        picks.push(item(sel, "scan", shared::footer_scan(EN), "Camera"));
    }
    picks.push(item(sel, "file", shared::footer_add_file(EN), "Paperclip"));
    blocks::menu("attach/add", vec![blocks::menu_section("", picks)], sel)
}

/// A detail page's attachment tags: the + menu's three picks and the picker's answer.
pub fn on(e: &mut Event<'_>, tag: &str, input: &Input, home: &str) -> Option<Outcome> {
    if let Some(outcome) = handle(e, tag, input) {
        return Some(outcome);
    }
    tag.strip_prefix("attach:").map(|kind| ask(kind, home))
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn display_name(name: &str) -> String {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if leaf.is_empty() || leaf.chars().any(char::is_control) {
        "Attachment".to_owned()
    } else {
        leaf.chars().take(200).collect()
    }
}

#[cfg(test)]
mod tests {
    use centraid_api_proto::core_v1 as wire;
    use centraid_domain::apps::entity::AttachmentRow;

    use super::super::selector::{Handler, Sel};
    use super::{add_choices, ask, content_route, display_name, item, valid_hash};

    #[test]
    fn preview_kind_respects_the_declared_type_and_infers_media_for_binary_files() {
        use wire::ShellPreviewKind::*;
        for (mime, name, expected) in [
            ("application/pdf", "a.mp4", Pdf),
            (" Application/PDF; charset=binary", "a", Pdf),
            ("image/jpeg", "a.wav", Image),
            ("text/plain; charset=utf-8", "a.avi", Text),
            (
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "a",
                Unspecified,
            ),
            ("", "a", Unspecified),
            ("audio/mpeg", "a.mp4", Audio),
            (" Video/Quicktime ; codecs=abc", "a", Video),
            ("application/ogg", "a", Audio),
            ("application/mp4", "a", Video),
            ("application/octet-stream", "a.m4A", Audio),
            ("application/octet-stream", "a.WEBM", Video),
            ("", "a.OGG", Audio),
            ("", "a.mov ", Video),
            ("application/octet-stream", "a.mp4.exe", Unspecified),
            ("application/zip", "a.mp4", Unspecified),
            ("audio/x-mpegURL", "a", Unsupported),
            ("audio/x-scpls", "a.mp3", Unsupported),
            ("video/mp4", "a.M3u8", Unsupported),
            ("application/vnd.apple.mpegurl", "a", Unsupported),
            ("audio/mpeg", "a.pls", Unsupported),
            ("application/dash+xml", "a", Unsupported),
        ] {
            assert_eq!(super::preview_kind(mime, name), expected, "{mime} {name}");
        }
    }

    fn attached(kind: &str, media_type: &str, size: Option<i64>) -> AttachmentRow {
        AttachmentRow {
            id: "a1".to_owned(),
            kind: kind.to_owned(),
            title: "Design review deck".to_owned(),
            media_type: media_type.to_owned(),
            size,
        }
    }

    #[test]
    fn an_attachment_says_its_kind_and_size_over_its_tile() {
        let mut sel = Sel::new();
        let pdf = item(
            &mut sel,
            &attached("document", "application/pdf", Some(212_000)),
            Handler::Back,
            "notes",
        );
        assert_eq!(pdf.meta, "PDF · 212 KB");
        assert!(matches!(
            pdf.mark.and_then(|mark| mark.kind),
            Some(wire::room_mark::Kind::Glyph(_))
        ));
        let photo = item(
            &mut sel,
            &attached("photo", "", Some(1_400_000)),
            Handler::Back,
            "notes",
        );
        assert_eq!(photo.meta, "Photo · 1.4 MB");
        assert!(matches!(
            photo.mark.and_then(|mark| mark.kind),
            Some(wire::room_mark::Kind::Thumb(_))
        ));
    }

    #[test]
    fn the_add_menu_is_photos_scan_files_with_their_icons() {
        let picks = |camera| {
            let menu = add_choices(&mut Sel::new(), camera);
            assert_eq!(menu.sections.len(), 1);
            menu.sections[0]
                .items
                .iter()
                .map(|item| (item.label.clone(), item.icon.clone()))
                .collect::<Vec<_>>()
        };
        let pick = |label: &str, icon: &str| (label.to_owned(), icon.to_owned());
        assert_eq!(
            picks(true),
            [
                pick("Photos", "Image"),
                pick("Scan", "Camera"),
                pick("Files", "Paperclip")
            ]
        );
        assert_eq!(
            picks(false),
            [pick("Photos", "Image"), pick("Files", "Paperclip")]
        );
    }

    #[test]
    fn each_pick_opens_its_own_picker_from_a_note_too() {
        use wire::shell_effect::Kind;
        for prefix in ["", "note-"] {
            let asked = |kind: &str| {
                let (tag, effect) = ask(&format!("{prefix}{kind}"), "n1").effect.expect("asks");
                assert_eq!(tag, format!("attachment:pick:{prefix}{kind}:n1"));
                effect
            };
            assert!(matches!(asked("photo"), Kind::PickPhoto(_)));
            assert!(matches!(asked("scan"), Kind::ScanDocument(_)));
            assert!(matches!(asked("file"), Kind::PickFile(_)));
        }
    }

    #[test]
    fn staged_content_hash_and_filename_are_checked_before_command() {
        assert!(valid_hash(&"a".repeat(64)));
        assert!(!valid_hash("../secret"));
        assert!(!valid_hash(&"g".repeat(64)));
        assert_eq!(display_name("/tmp/scan.pdf"), "scan.pdf");
        assert_eq!(display_name("C:\\tmp\\scan.pdf"), "scan.pdf");
        assert_eq!(display_name("../"), "Attachment");
    }

    #[test]
    fn imported_content_uses_a_via_allowed_for_its_document_or_photo_kind() {
        assert_eq!(
            content_route("file", "application/pdf", "scan.pdf"),
            Some(("document.add", "upload"))
        );
        assert_eq!(
            content_route("file", "image/jpeg", "tree.jpg"),
            Some(("document.add", "upload"))
        );
        assert_eq!(
            content_route("scan", "application/pdf", "scan.pdf"),
            Some(("document.add", "scan"))
        );
        assert_eq!(
            content_route("scan", "image/png", "scan.png"),
            Some(("photo.add", "scan"))
        );
        let picker = Some(("photo.add", "picker"));
        for kind in ["photo", "camera", "picture", "edited"] {
            assert_eq!(content_route(kind, "image/jpeg", "tree.jpg"), picker);
            assert_eq!(content_route(kind, "application/pdf", "tree.pdf"), None);
            assert_eq!(content_route(kind, "audio/mpeg", "song.mp3"), None);
            assert_eq!(
                content_route(kind, "video/mp4", "tree.mp4"),
                if kind == "picture" { picker } else { None }
            );
        }
        assert_eq!(
            content_route("picture", "video/quicktime", "tree.mov"),
            picker
        );
        assert_eq!(content_route("picture", "video/mp4", "network.m3u8"), None);
        assert_eq!(content_route("unknown", "image/png", "file.png"), None);
    }
}
