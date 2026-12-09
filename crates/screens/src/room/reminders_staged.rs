//! What the inline add row holds beside its title: the accessory bar, a notes line, and the date,
//! tag, star, links and photo staged until Return adds the reminder. The staged choices live in the
//! page's own fields, so they end with the page.

use centraid_api_proto::core_v1 as wire;
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use serde_json::{Value, json};

use super::blocks;
use super::form;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, photos, reminders as words, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "capture:staged:";
const STATE: &str = "capture.staged";
const NOTES: &str = "capture_notes";
const TAG: &str = "capture_tag";
const LINK: &str = "capture_link";
const LINK_MATCHES: usize = 5;

#[derive(Default)]
struct Staged {
    panel: String,
    due: String,
    star: bool,
    links: Vec<(String, String, String)>,
    photo: Option<Photo>,
}

struct Photo {
    blob: String,
    media_type: String,
    size: i64,
    name: String,
}

fn load(fields: &mut super::field::Fields) -> Staged {
    let held: Value = serde_json::from_str(fields.get_or(STATE, "").value()).unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Staged {
        panel: text(&held["panel"]),
        due: text(&held["due"]),
        star: held["star"].as_bool().unwrap_or(false),
        links: held["links"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|link| (text(&link[0]), text(&link[1]), text(&link[2])))
            .collect(),
        photo: held["photo"].is_object().then(|| Photo {
            blob: text(&held["photo"]["blob"]),
            media_type: text(&held["photo"]["media_type"]),
            size: held["photo"]["size"].as_i64().unwrap_or(0),
            name: text(&held["photo"]["name"]),
        }),
    }
}

fn save(fields: &mut super::field::Fields, staged: &Staged) {
    let photo = staged.photo.as_ref().map(|photo| {
        json!({ "blob": photo.blob, "media_type": photo.media_type, "size": photo.size,
                "name": photo.name })
    });
    let held = json!({ "panel": staged.panel, "due": staged.due, "star": staged.star,
                       "links": staged.links, "photo": photo });
    fields.reset(STATE, held.to_string());
}

/// The fields under the title: notes always, the tag or link box while its key is on.
pub(super) fn fields(b: &mut Build<'_>) -> Vec<wire::RoomField> {
    let staged = load(&mut b.ui.fields);
    let line = |b: &mut Build<'_>, name: &str, hint: &str| {
        form::text(
            &mut b.sel,
            &mut b.ui.fields,
            name,
            "",
            wire::RoomTextKind::Line,
            "",
            500,
        )
        .hint(hint)
        .build()
    };
    let mut fields = vec![line(b, NOTES, &words::capture_notes(EN))];
    match staged.panel.as_str() {
        "tag" => fields.push(line(b, TAG, &words::capture_tag(EN))),
        "link" => fields.push(line(b, LINK, &words::capture_link(EN))),
        _ => {}
    }
    fields
}

/// The link matches under the title, which scroll with the page.
pub(super) fn matches(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
    let staged = load(&mut b.ui.fields);
    let mut out = Vec::new();
    if staged.panel == "link" {
        let query = b.ui.fields.value(LINK).unwrap_or("").trim().to_owned();
        if !query.is_empty() {
            let kinds = ["note", "person", "document", "photo"]
                .map(str::to_owned)
                .to_vec();
            if let Ok(SearchAnswer::Data { page, .. }) =
                b.door
                    .search_page(&SearchRequest::across(kinds, query, LINK_MATCHES))
            {
                for hit in page.rows {
                    let kind = super::link_picker::kind_word(&hit.entity);
                    out.push(
                        blocks::row(
                            &mut b.sel,
                            &format!("capture/match/{}", hit.id),
                            &hit.title,
                            Handler::Tag(format!(
                                "{PREFIX}link:{}:{}:{}",
                                hit.entity, hit.id, hit.title
                            )),
                        )
                        .meta(&kind)
                        .into_block(),
                    );
                }
            }
        }
    }
    out
}

/// What is staged and the bar of keys, as the page's own pinned section so both shells float it
/// above the keyboard; `understood` lights the Date key for a date read from the typed title.
pub(super) fn keys(b: &mut Build<'_>, understood: bool) -> wire::RoomBlock {
    let staged = load(&mut b.ui.fields);
    let mut out = Vec::new();
    for (id, title, kind) in &staged.links {
        out.push(
            blocks::still_row(&mut b.sel, &format!("capture/link/{id}"), title)
                .meta(&fill(
                    &words::capture_link_kind(EN),
                    &[("kind", &super::link_picker::kind_word(kind))],
                ))
                .remove_key(
                    &mut b.sel,
                    &format!("capture/link/{id}/remove"),
                    &fill(&shared::link_remove_named(EN), &[("title", title)]),
                    Handler::Tag(format!("{PREFIX}unlink:{id}")),
                )
                .into_block(),
        );
    }
    if staged.photo.is_some() {
        out.push(
            blocks::still_row(&mut b.sel, "capture/photo", &photos::photos_count(EN, 1))
                .meta(&shared::footer_photo(EN))
                .remove_key(
                    &mut b.sel,
                    "capture/photo/remove",
                    &fill(
                        &shared::link_remove_named(EN),
                        &[("title", &photos::photos_count(EN, 1))],
                    ),
                    Handler::Tag(format!("{PREFIX}nophoto")),
                )
                .into_block(),
        );
    }
    let key = |b: &mut Build<'_>, name: &str, label: String, icon: &str, on: bool| {
        let mut action = blocks::action(
            &mut b.sel,
            &format!("capture/key/{name}"),
            &label,
            icon,
            Handler::Tag(format!("{PREFIX}{name}")),
        );
        action.primary = on;
        action
    };
    if staged.panel == "date" {
        let days = [
            ("today", shared::today(EN)),
            ("tomorrow", shared::tomorrow(EN)),
            ("week", words::capture_next_week(EN)),
        ]
        .map(|(name, label)| {
            let on = staged.due == name;
            key(b, &format!("due:{name}"), label, "", on)
        });
        out.push(blocks::action_pills(days.to_vec()));
    }
    let keys = vec![
        key(
            b,
            "date",
            words::capture_date(EN),
            "Calendar",
            understood || !staged.due.is_empty(),
        ),
        key(
            b,
            "tag",
            words::capture_tag(EN),
            "Tag",
            staged.panel == "tag",
        ),
        key(b, "star", words::capture_star(EN), "Star", staged.star),
        key(
            b,
            "link",
            words::capture_link(EN),
            "Link",
            staged.panel == "link",
        ),
        key(
            b,
            "photo",
            words::capture_photo(EN),
            "Image",
            staged.photo.is_some(),
        ),
    ];
    out.push(blocks::action_pills(keys));
    blocks::section(&mut b.sel, "section/capture-keys", "")
        .pinned()
        .blocks(out)
        .into_block()
}

/// Answers the bar's own tags; `None` for any other tag.
pub(super) fn on(e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    let name = tag.strip_prefix(PREFIX)?;
    let mut staged = load(&mut e.ui.fields);
    if let Input::Effect(result) = input {
        if let Some(wire::shell_effect_result::Outcome::Picked(picked)) = &result.outcome
            && let Some(item) = picked.items.first()
            && let Some(handle) = item.stage_handle.as_ref()
            && let Ok(size) = i64::try_from(handle.byte_size)
        {
            staged.photo = Some(Photo {
                blob: handle.content_hash.clone(),
                media_type: item.media_type.clone(),
                size,
                name: item.name.clone(),
            });
            save(&mut e.ui.fields, &staged);
        }
        return Some(Outcome::default());
    }
    match name {
        "date" | "tag" | "link" => {
            staged.panel = if staged.panel == name {
                String::new()
            } else {
                name.to_owned()
            };
        }
        "star" => staged.star = !staged.star,
        "nophoto" => staged.photo = None,
        "photo" => {
            return Some(Outcome::effect(
                &format!("{PREFIX}photo"),
                wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto {
                    multiple: false,
                    video: false,
                    for_chat: false,
                }),
            ));
        }
        _ => {
            if let Some(due) = name.strip_prefix("due:") {
                staged.due = if staged.due == due {
                    String::new()
                } else {
                    due.to_owned()
                };
            } else if let Some(id) = name.strip_prefix("unlink:") {
                staged.links.retain(|(linked, _, _)| linked != id);
            } else if let Some(rest) = name.strip_prefix("link:") {
                let mut parts = rest.splitn(3, ':');
                if let (Some(kind), Some(id), Some(title)) =
                    (parts.next(), parts.next(), parts.next())
                    && !staged.links.iter().any(|(linked, _, _)| linked == id)
                {
                    staged
                        .links
                        .push((id.to_owned(), title.to_owned(), kind.to_owned()));
                }
                staged.panel.clear();
                e.ui.fields.reset(LINK, "");
            }
        }
    }
    save(&mut e.ui.fields, &staged);
    Some(Outcome::default())
}

/// The staged due and notes as `task.add` takes them; a date typed into the title wins.
pub(super) fn into_add(e: &mut Event<'_>, add: &mut Value) {
    let staged = load(&mut e.ui.fields);
    let today = e.door.today();
    if add.get("due").is_none() {
        let days = match staged.due.as_str() {
            "today" => Some(0),
            "tomorrow" => Some(1),
            "week" => Some(7),
            _ => None,
        };
        if let Some(days) = days {
            add["due"] = json!(e.door.shift_day(&today, days));
        }
    }
    let notes = e.ui.fields.value(NOTES).unwrap_or("").trim().to_owned();
    if !notes.is_empty() {
        add["description"] = json!(notes);
    }
}

/// The star, tag, links and photo, put on the reminder just added; then the bar is empty again.
pub(super) fn after_add(e: &mut Event<'_>, id: &str) -> Result<(), String> {
    let staged = load(&mut e.ui.fields);
    let mut acts = Vec::new();
    if staged.star {
        acts.push(Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        ));
    }
    let tag = e.ui.fields.value(TAG).unwrap_or("").trim().to_owned();
    if !tag.is_empty() {
        acts.push(Act::new("tag.add", json!({ "ids": [id], "label": tag })));
    }
    for (linked, _, _) in &staged.links {
        acts.push(Act::new("link.add", json!({ "a": id, "b": linked })));
    }
    if let Some(photo) = &staged.photo {
        acts.push(Act::new(
            "photo.add",
            json!({
                "arrived_label": photo.name,
                "arrived_via": "picker",
                "blob": photo.blob,
                "media_type": photo.media_type,
                "size": photo.size,
                "title": photo.name,
                "home": id,
            }),
        ));
    }
    for name in [STATE, NOTES, TAG, LINK] {
        e.ui.fields.reset(name, "");
    }
    for act in acts {
        e.door.act(&act).map_err(|refused| refused.0)?;
    }
    Ok(())
}
