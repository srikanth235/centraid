use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, photos as reads};
use centraid_domain::read::{Args, Read};
use rand::RngCore as _;
use serde_json::{Value, json};

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, fill, home as home_words, photos as words, shared};

pub const PHOTOS: &str = "photos";
pub const COLLECTIONS: &str = "photos/collections";
const SHELF_STARRED: &str = "photos/shelf/starred";
const SHELF_VIDEOS: &str = "photos/shelf/videos";
pub const PLACES: &str = "photos/places";
pub const NEW_ALBUM: &str = "photos/albums/new";
pub const NEW_PLACE: &str = "photos/places/new";
pub const TRASH: &str = "photos/trash";
const FREE_SPACE: &str = "photos/free-space";
const FREE_SPACE_BATCH: u64 = 100;

const EN: Locale = Locale::En;

fn reload_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    base: Args,
    loaded: usize,
) -> Result<centraid_domain::read::Answer<R>, super::door::Refused> {
    let mut args = base.clone();
    let mut rows = Vec::new();
    let mut next = None;
    let mut previous_cursor: Option<String> = None;
    while rows.len() < loaded {
        let answer = b.run(read, &args)?;
        rows.extend(answer.rows);
        next = answer.next;
        let Some(cursor) = next.clone() else {
            break;
        };
        if previous_cursor.as_deref() == Some(cursor.as_str()) {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        previous_cursor = Some(cursor.clone());
        args = base.clone().after(cursor);
    }
    Ok(centraid_domain::read::Answer { rows, next })
}

fn trashed_kind(b: &mut Build<'_>, id: &str) -> Result<Option<String>, super::door::Refused> {
    const MAX_TRASH_ROWS: usize = 100_000;
    let base = Args::new();
    let mut args = base.clone();
    let mut seen = BTreeSet::new();
    let mut scanned = 0usize;
    loop {
        let answer = b.run(&reads::TRASH, &args)?;
        scanned = scanned.saturating_add(answer.rows.len());
        if scanned > MAX_TRASH_ROWS {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        if let Some(row) = answer.rows.into_iter().find(|row| row.id == id) {
            return Ok(Some(row.kind));
        }
        let Some(cursor) = answer.next else {
            return Ok(None);
        };
        if !seen.insert(cursor.clone()) {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        args = base.clone().after(cursor);
    }
}

fn photo_position(
    b: &mut Build<'_>,
    photo_id: &str,
) -> Result<(Option<String>, Option<String>, usize, usize), super::door::Refused> {
    let base = Args::new();
    let mut args = base.clone();
    let mut seen_cursors = BTreeSet::new();
    let mut previous_id = None;
    let mut previous_ref = None;
    let mut next_ref = None;
    let mut index = None;
    let mut count = 0_usize;

    loop {
        let answer = b.run(&reads::LIBRARY_GRID, &args)?;
        for row in &answer.rows {
            if index.is_none() {
                if row.id == photo_id {
                    index = Some(count);
                    previous_ref.clone_from(&previous_id);
                } else {
                    previous_id = Some(row.id.clone());
                }
            } else if next_ref.is_none() {
                next_ref = Some(row.id.clone());
            }
            count = count.saturating_add(1);
        }

        let Some(cursor) = answer.next else {
            break;
        };
        if !seen_cursors.insert(cursor.clone()) {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        args = base.clone().after(cursor);
    }

    let Some(index) = index else {
        return Err(super::door::Refused(shared::read_failed(EN)));
    };
    Ok((previous_ref, next_ref, index, count.max(1)))
}

fn photo_at_position(
    reader: &centraid_domain::read::Reader,
    position: usize,
) -> Result<Option<String>, super::door::Refused> {
    let base = Args::new();
    let mut args = base.clone();
    let mut seen_cursors = BTreeSet::new();
    let mut offset = 0_usize;
    loop {
        let answer = reader
            .run(&reads::LIBRARY_GRID, &args)
            .map_err(|error| super::door::Refused(error.to_string()))?;
        if position < offset.saturating_add(answer.rows.len()) {
            return Ok(answer.rows.get(position - offset).map(|row| row.id.clone()));
        }
        offset = offset.saturating_add(answer.rows.len());
        let Some(cursor) = answer.next else {
            return Ok(None);
        };
        if !seen_cursors.insert(cursor.clone()) {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        args = base.clone().after(cursor);
    }
}
const VIEW_PREF_KEY: &str = "view.photos";
const MAX_NAME_CHARS: usize = 200;
const FILTER_VIDEOS: &str = "filter/videos";
const FILTER_SCANS: &str = "filter/scans";
const FILTER_STARRED: &str = "filter/starred";

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(PHOTOS, || Box::new(LibraryPage::default()))
        .exact(COLLECTIONS, || Box::new(Collections))
        .exact(SHELF_STARRED, || Box::new(ShelfPage::new(Shelf::Starred)))
        .exact(SHELF_VIDEOS, || Box::new(ShelfPage::new(Shelf::Videos)))
        .exact(PLACES, || Box::new(PlacesList::default()))
        .exact(NEW_ALBUM, || Box::new(NewAlbumForm::default()))
        .exact(NEW_PLACE, || Box::new(NewPlaceForm::default()))
        .exact(TRASH, || Box::new(PhotosTrash::default()))
        .exact("photos/trash/empty", || Box::new(EmptyTrashConfirm))
        .exact(FREE_SPACE, || Box::new(FreeSpaceReview::default()))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("photos/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(id) = key.strip_prefix("photos/slideshow/") {
                return Some(Box::new(SlideshowStage { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("photos/photo/") {
                if let Some(id) = rest.strip_suffix("/link") {
                    return Some(Box::new(super::link_picker::LinkPicker::new(
                        id.to_owned(),
                        format!("photos/photo/{id}"),
                        words::title(EN),
                    )));
                }
                if let Some(id) = rest.strip_suffix("/edited-copy") {
                    return Some(Box::new(EditedCopyPage {
                        source_id: id.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/versions") {
                    return Some(super::versions::page(
                        &format!("photos/photo/{id}/versions"),
                        id,
                        &words::title(EN),
                    ));
                }
                if let Some(id) = rest.strip_suffix("/albums") {
                    return Some(Box::new(PickAlbumForPhoto {
                        photo_id: id.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/place") {
                    return Some(Box::new(PickPlaceForPhoto {
                        photo_id: id.to_owned(),
                        expected_rev: None,
                    }));
                }
                return Some(Box::new(PhotoViewer {
                    id: rest.to_owned(),
                    details_open: false,
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/album/") {
                if let Some(id) = rest.strip_suffix("/add") {
                    return Some(Box::new(AddPhotosToAlbum {
                        album_id: id.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashAlbumConfirm { id: id.to_owned() }));
                }
                return Some(Box::new(AlbumDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/place/") {
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(RenamePlaceForm::new(id.to_owned())));
                }
                if let Some((from, into)) = rest.split_once("/merge/") {
                    return Some(Box::new(MergePlaceConfirm {
                        from: from.to_owned(),
                        into: into.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(MergePlacePick { id: id.to_owned() }));
                }
                return Some(Box::new(PlaceDetail {
                    id: rest.to_owned(),
                }));
            }
            None
        }))
}

fn mint_uuid_v7(now_ms: i64) -> String {
    let mut bytes = [0u8; 16];
    let ts = u64::try_from(now_ms.max(0)).unwrap_or(0);
    bytes[0] = ((ts >> 40) & 0xff) as u8;
    bytes[1] = ((ts >> 32) & 0xff) as u8;
    bytes[2] = ((ts >> 24) & 0xff) as u8;
    bytes[3] = ((ts >> 16) & 0xff) as u8;
    bytes[4] = ((ts >> 8) & 0xff) as u8;
    bytes[5] = (ts & 0xff) as u8;
    rand::rng().fill_bytes(&mut bytes[6..]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

fn committed_pop(done: super::door::Done, sentence: &str) -> Outcome {
    if !done.supersedes_undo {
        return Outcome::pop();
    }
    let mut outcome = Outcome::done(sentence, done.undo);
    outcome.nav = super::screen::Nav::Pop;
    outcome
}

fn draft_key(door: &dyn Door, kind: &str) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        None
    } else {
        Some(format!("draft.{vault}.{kind}"))
    }
}

fn load_zoom(door: &dyn Door) -> wire::RoomPhotoZoom {
    let Some(raw) = door.device_get(VIEW_PREF_KEY) else {
        return wire::RoomPhotoZoom::Months;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return wire::RoomPhotoZoom::Months;
    };
    match val.get("zoom").and_then(Value::as_str) {
        Some("years") => wire::RoomPhotoZoom::Years,
        Some("all") => wire::RoomPhotoZoom::All,
        _ => wire::RoomPhotoZoom::Months,
    }
}

fn save_zoom(door: &dyn Door, zoom: wire::RoomPhotoZoom) {
    let label = match zoom {
        wire::RoomPhotoZoom::Years => "years",
        wire::RoomPhotoZoom::All => "all",
        _ => "months",
    };
    let payload = json!({ "v": 1, "zoom": label }).to_string();
    let _ = door.device_put(VIEW_PREF_KEY, &payload);
}

fn originals_unbacked_up(door: &dyn Door) -> bool {
    let Ok(resp) = door.call(&wire::Request {
        kind: Some(wire::request::Kind::BackupStatus(
            wire::BackupStatusRequest {},
        )),
    }) else {
        return true;
    };
    match resp.kind {
        Some(wire::response::Kind::BackupStatus(status)) => {
            status.destinations.is_empty()
                || status.acked_at_ms.is_none()
                || status.pending_bytes > 0
        }
        _ => true,
    }
}

fn releasable_batch(door: &dyn Door) -> Result<Vec<wire::Releasable>, String> {
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Releasable(wire::ReleasableRequest {
                limit: FREE_SPACE_BATCH,
            })),
        })
        .map_err(|_| words::free_up_space_failed(EN))?;
    match response.kind {
        Some(wire::response::Kind::Releasable(answer)) => Ok(answer.items),
        _ => Err(words::free_up_space_failed(EN)),
    }
}

fn acknowledge_released(door: &dyn Door, items: &[wire::Releasable]) -> Result<u32, String> {
    let mut hashes = items
        .iter()
        .map(|item| item.content_hash.clone())
        .collect::<Vec<_>>();
    hashes.sort();
    hashes.dedup();
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Released(wire::ReleasedRequest {
                content_hash: hashes,
            })),
        })
        .map_err(|_| words::free_up_space_failed(EN))?;
    match response.kind {
        Some(wire::response::Kind::Released(answer)) => Ok(answer.recorded),
        _ => Err(words::free_up_space_failed(EN)),
    }
}

fn confirmed_deleted_items<'a>(
    items: &'a [wire::Releasable],
    deleted_refs: &[String],
) -> Option<Vec<&'a wire::Releasable>> {
    let requested = items
        .iter()
        .map(|item| item.os_ref.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let deleted = deleted_refs
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    if requested.len() != items.len()
        || deleted.len() != deleted_refs.len()
        || deleted.is_empty()
        || deleted
            .iter()
            .any(|reference| !requested.contains(reference))
    {
        return None;
    }
    Some(
        items
            .iter()
            .filter(|item| deleted.contains(item.os_ref.as_str()))
            .collect(),
    )
}

fn kept_album_ids(door: &dyn Door) -> Result<std::collections::BTreeSet<String>, String> {
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Originals(wire::OriginalsRequest {
                op: Some(wire::originals_request::Op::Kept(wire::KeptAlbumsRead {})),
            })),
        })
        .map_err(|_| words::free_up_space_failed(EN))?;
    match response.kind {
        Some(wire::response::Kind::Originals(answer)) => {
            Ok(answer.kept_album_ids.into_iter().collect())
        }
        _ => Err(words::free_up_space_failed(EN)),
    }
}

fn set_album_kept(door: &dyn Door, album_id: &str, keep: bool) -> Result<(), String> {
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Originals(wire::OriginalsRequest {
                op: Some(wire::originals_request::Op::Keep(
                    wire::KeepAlbumOriginals {
                        album_id: album_id.to_owned(),
                        keep,
                    },
                )),
            })),
        })
        .map_err(|_| words::free_up_space_failed(EN))?;
    if matches!(response.kind, Some(wire::response::Kind::Originals(_))) {
        Ok(())
    } else {
        Err(words::free_up_space_failed(EN))
    }
}

fn short_day(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

/// `4 November 2026`: a photo's day as its viewer titles it.
fn stamp_date(day: &str) -> String {
    let month = civil::month_of(EN, day);
    match (civil::day_of_month_of(day), day.get(..4)) {
        (Some(dom), Some(year)) if !month.is_empty() => format!("{dom} {month} {year}"),
        _ => day.to_owned(),
    }
}

/// `Wed 4 November` out of a stamp.
fn day_words(iso: &str) -> String {
    civil::day_month(EN, short_day(iso))
}

/// The file format a member knows (`JPEG`, `HEIC`, `MOV`), never the media type.
fn format_name(media_type: &str) -> String {
    let sub = media_type.rsplit('/').next().unwrap_or(media_type);
    match sub {
        "quicktime" => "MOV".to_owned(),
        "x-adobe-dng" => "DNG".to_owned(),
        other => other.trim_start_matches("x-").to_uppercase(),
    }
}

fn format_bytes(bytes: i64) -> String {
    crate::kit::quantity::Quantity::bytes(bytes.max(0))
        .words(EN, crate::kit::quantity::UnitsPref::Metric)
}

fn format_duration(seconds: Option<f64>) -> String {
    let Some(secs) = seconds else {
        return String::new();
    };
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins}:{rem:02}")
}

fn aspect_milli(width: Option<i64>, height: Option<i64>) -> u32 {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => ((w * 1000) / h).clamp(300, 3000) as u32,
        _ => 1000,
    }
}

fn tile_kind(form: &str) -> wire::RoomPhotoTileKind {
    match form {
        "video" => wire::RoomPhotoTileKind::Video,
        "scan" => wire::RoomPhotoTileKind::Scan,
        _ => wire::RoomPhotoTileKind::Photo,
    }
}

fn media_kind(form: &str) -> wire::RoomMediaKind {
    match form {
        "video" => wire::RoomMediaKind::Video,
        "scan" => wire::RoomMediaKind::Scan,
        _ => wire::RoomMediaKind::Image,
    }
}

/// `November 2026` out of a `YYYY-MM-…` stamp, or the stamp when it holds no month.
fn month_title(stamp: &str) -> String {
    let month = civil::month_of(EN, stamp);
    match stamp.get(..4) {
        Some(year) if !month.is_empty() => format!("{month} {year}"),
        _ => stamp.to_owned(),
    }
}

/// `Wed, Nov 4`, with `, 2025` when the day is not in `current_year`.
fn photo_day_title(day: &str, current_year: &str) -> String {
    let weekday = civil::weekday_short(EN, day);
    let month = day
        .get(5..7)
        .and_then(|digits| digits.parse().ok())
        .map(|month| civil::month_short(EN, month))
        .unwrap_or_default();
    let Some(dom) =
        civil::day_of_month_of(day).filter(|_| !weekday.is_empty() && !month.is_empty())
    else {
        return day.to_owned();
    };
    let head = format!("{weekday}, {month} {dom}");
    match day.get(..4) {
        Some(year) if year != current_year => format!("{head}, {year}"),
        _ => head,
    }
}

fn build_photo_sections(
    sel: &mut Sel,
    rows: &[reads::PhotoTile],
    zoom: wire::RoomPhotoZoom,
    today: &str,
    selecting: bool,
    is_picked: impl Fn(&str) -> bool,
) -> Vec<wire::RoomPhotoSection> {
    let mut grouped: BTreeMap<String, Vec<wire::RoomPhotoTile>> = BTreeMap::new();
    for tile in rows {
        let stamp = tile.taken_at.as_deref().unwrap_or(&tile.at);
        let key = match zoom {
            wire::RoomPhotoZoom::Years => stamp.get(..4),
            wire::RoomPhotoZoom::Months => stamp.get(..7),
            _ => stamp.get(..10),
        }
        .unwrap_or(stamp)
        .to_owned();
        let id = &tile.id;
        let handler = if selecting {
            Handler::Pick(id.clone())
        } else {
            Handler::Open(format!("photos/photo/{id}"))
        };
        let label = if tile.title.is_empty() {
            civil::long_day(EN, short_day(stamp))
        } else {
            tile.title.clone()
        };
        grouped.entry(key).or_default().push(wire::RoomPhotoTile {
            selector_id: sel.on(format!("tile/{id}"), handler),
            kind: tile_kind(&tile.form) as i32,
            thumb: Some(wire::RoomThumb {
                r#ref: tile.id.clone(),
                alt: label.clone(),
                hue_key: "photos".to_owned(),
            }),
            aspect_milli: aspect_milli(tile.width, tile.height),
            duration_label: format_duration(tile.duration_s),
            starred: tile.starred,
            selected: is_picked(id),
            a11y_label: label,
        });
    }
    let current_year = today.get(..4).unwrap_or_default();
    let mut last_month = String::new();
    grouped
        .into_iter()
        .rev()
        .map(|(key, tiles)| match zoom {
            wire::RoomPhotoZoom::Years => wire::RoomPhotoSection {
                heading: key,
                tiles,
                day: String::new(),
            },
            wire::RoomPhotoZoom::Months => wire::RoomPhotoSection {
                heading: month_title(&key),
                tiles,
                day: String::new(),
            },
            _ => {
                let month = key.get(..7).unwrap_or(&key).to_owned();
                let heading = if month == last_month {
                    String::new()
                } else {
                    month_title(&month)
                };
                last_month = month;
                wire::RoomPhotoSection {
                    heading,
                    day: photo_day_title(&key, current_year),
                    tiles,
                }
            }
        })
        .collect()
}

fn photos_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "camera_roll");
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/library",
            &words::tab_library(EN),
            "Image",
            active_tab == PHOTOS,
        ),
        frame::tab(
            sel,
            "tab/collections",
            &words::tab_collections(EN),
            "Layers",
            active_tab == COLLECTIONS,
        ),
    ];
    let mut more_trash = blocks::menu_item(
        sel,
        "more/trash",
        &shared::trash_entry(EN),
        Handler::Open(TRASH.to_owned()),
    );
    more_trash.secondary = shared::trash_entry_meta(EN);
    let mut more_items = vec![
        blocks::menu_item(
            sel,
            "more/export",
            &words::more_export(EN),
            Handler::Tag("more:export".to_owned()),
        ),
        more_trash,
    ];
    if b.door.photo_delete_supported() {
        more_items.insert(
            1,
            blocks::menu_item(
                sel,
                "more/free-space",
                &words::free_up_space_review(EN),
                Handler::Open(FREE_SPACE.to_owned()),
            ),
        );
    }
    more_items.splice(0..0, follow_rows);
    let more_menu = blocks::menu(
        "band/more/menu",
        vec![blocks::menu_section("", more_items)],
        sel,
    );
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn handle_more_or_nav(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/library" => Some(Outcome::replace(PHOTOS)),
        "tab:tab/collections" => Some(Outcome::replace(COLLECTIONS)),
        "more:export" => Some(super::export::ask(
            "photo.export_zip",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        "more:free-space" => Some(Outcome::push(FREE_SPACE)),
        _ => None,
    }
}

fn selection_actions(sel: &mut Sel, ids: &[String]) -> Vec<wire::RoomMenuItem> {
    if ids.is_empty() {
        return Vec::new();
    }
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            Handler::Open(super::organize::route(ids)),
        ),
        blocks::menu_item(
            sel,
            "selection/star",
            &words::menu_star(EN),
            Handler::Act(Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": ids }),
            )),
        ),
        trash,
    ]
}

struct LibraryPage {
    loaded: usize,
    zoom: Option<wire::RoomPhotoZoom>,
}

impl Default for LibraryPage {
    fn default() -> Self {
        Self {
            loaded: 50,
            zoom: None,
        }
    }
}

impl RoomScreen for LibraryPage {
    fn key(&self) -> String {
        PHOTOS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let zoom = *self.zoom.get_or_insert_with(|| load_zoom(b.door));
        let only_videos = b.ui.is_filtered(FILTER_VIDEOS);
        let only_scans = b.ui.is_filtered(FILTER_SCANS);
        let only_starred = b.ui.is_filtered(FILTER_STARRED);
        let term = b.ui.search_term().trim().to_owned();

        let answer = if only_starred {
            reload_pages(b, &reads::STARRED, Args::new(), self.loaded)
        } else if only_videos {
            reload_pages(
                b,
                &reads::BY_FORM,
                Args::new().text("form", "video"),
                self.loaded,
            )
        } else if only_scans {
            reload_pages(
                b,
                &reads::BY_FORM,
                Args::new().text("form", "scan"),
                self.loaded,
            )
        } else {
            reload_pages(b, &reads::LIBRARY_GRID, Args::new(), self.loaded)
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, PHOTOS)
                    .title(&words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let rows = answer.rows;
        if !term.is_empty()
            && let Err(sentence) =
                search_view::load(b.ui, b.door, &["photo", "album", "place"], &term)
        {
            return room(wire::RoomKind::AppPlace, PHOTOS)
                .title(&words::title(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }

        let ids: Vec<String> = if term.is_empty() {
            rows.iter().map(|r| r.id.clone()).collect()
        } else {
            b.ui.search_hits().iter().map(|r| r.id.clone()).collect()
        };
        b.ui.list(ids);

        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();

        let mut f_videos = blocks::menu_item(
            &mut b.sel,
            FILTER_VIDEOS,
            &words::filter_videos(EN),
            Handler::Filter(FILTER_VIDEOS.to_owned()),
        );
        f_videos.checked = only_videos;
        let mut f_scans = blocks::menu_item(
            &mut b.sel,
            FILTER_SCANS,
            &words::filter_scans(EN),
            Handler::Filter(FILTER_SCANS.to_owned()),
        );
        f_scans.checked = only_scans;
        let mut f_starred = blocks::menu_item(
            &mut b.sel,
            FILTER_STARRED,
            &words::filter_starred(EN),
            Handler::Filter(FILTER_STARRED.to_owned()),
        );
        f_starred.checked = only_starred;

        let filter_menu = blocks::menu(
            "photos-filter-menu",
            vec![blocks::menu_section(
                &words::filter_section_show(EN),
                vec![f_videos, f_scans, f_starred],
            )],
            &mut b.sel,
        );

        let mut content = Vec::new();
        if !term.is_empty() {
            content = search_view::rows(&mut b.sel, b.ui, selecting);
            if content.is_empty() {
                let body = fill(&words::empty_search_body(EN), &[("term", &term)]);
                content.push(blocks::empty(
                    glyph("Search", "photos"),
                    &words::empty_search_title(EN),
                    &body,
                    None,
                ));
            }
        } else if rows.is_empty() {
            if only_videos || only_scans || only_starred {
                let clear_filters = blocks::action(
                    &mut b.sel,
                    "filters/clear",
                    &shared::kit_clear_filters(EN),
                    "Filter",
                    Handler::FilterClear,
                );
                content.push(blocks::empty(
                    glyph("Image", "photos"),
                    &words::empty_filtered_photos(EN),
                    &words::empty_filtered_photos(EN),
                    Some(clear_filters),
                ));
            } else if term.is_empty() {
                let refused = first::refused(b.door, "photos").then(|| {
                    (
                        home_words::refused_photos_title(EN),
                        home_words::refused_photos_body(EN),
                    )
                });
                content.push(first::first_open(
                    b,
                    first::FirstOpen {
                        app: "photos",
                        icon: "Image",
                        hue: "photos",
                        sentence: home_words::first_open_photos(EN),
                        action: Some((
                            first::import("photos"),
                            home_words::first_open_import_photos(EN),
                        )),
                        tail: first::Tail::OrAdd,
                        refused,
                    },
                ));
            }
        } else {
            let today = b.door.today();
            let sections = build_photo_sections(&mut b.sel, &rows, zoom, &today, selecting, |id| {
                b.ui.is_picked(id)
            });
            let next_page = if answer.next.is_some() {
                b.sel.on("grid/more", Handler::NextPage("grid".to_owned()))
            } else {
                String::new()
            };
            blocks::canvas(&mut b.sel, "photo-grid-zoom", "zoom");
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: zoom as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
            }));
        }

        let sel_actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = photos_band(b, PHOTOS);

        let mut built = room(wire::RoomKind::AppPlace, PHOTOS)
            .title(&words::title(EN))
            .filter(&mut b.sel, filter_menu, b.ui)
            .key(
                &mut b.sel,
                "header/select",
                wire::RoomKeyRole::Tool,
                "Check",
                &shared::menu_select(EN),
                Handler::SelectMode(true),
            )
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions)
            .ready(content)
            .build();
        if let Some(search) = built.search.as_mut() {
            search_view::decorate(&mut b.sel, search, b.ui);
        }
        built
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::attachments::handle(e, tag, input) {
            return outcome;
        }
        if let Some(out) = super::export::handle(e, tag, input) {
            return out;
        }
        if let Some(out) = handle_more_or_nav(e, tag) {
            return out;
        }
        if tag == "selection/trash" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            return match e.door.act(&Act::new("entity.trash", json!({ "ids": ids }))) {
                Ok(done) => {
                    e.ui.select_mode(false);
                    Outcome::done(&done.sentence, done.undo)
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag == "selection/star" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            return match e.door.act(&Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": ids }),
            )) {
                Ok(done) => {
                    e.ui.select_mode(false);
                    Outcome::done(&done.sentence, done.undo)
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Input::Canvas(wire::room_canvas_event::Kind::PhotoZoom(z)) = input {
            let next = wire::RoomPhotoZoom::try_from(z.zoom).unwrap_or(wire::RoomPhotoZoom::Months);
            self.zoom = Some(next);
            save_zoom(e.door, next);
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PhotoViewer {
    id: String,
    details_open: bool,
}

impl RoomScreen for PhotoViewer {
    fn key(&self) -> String {
        format!("photos/photo/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let detail = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = detail else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::not_found(EN),
                    "",
                    None,
                )])
                .build();
        };

        let (previous_ref, next_ref, pos, count) = match photo_position(b, &self.id) {
            Ok(position) => position,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&photo.title)
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut facts = Vec::new();
        if !photo.title.is_empty() {
            facts.push(blocks::fact(
                &words::fact_caption(EN),
                &photo.title,
                wire::RoomFactKind::Text,
            ));
        }
        facts.extend([
            blocks::fact(
                &words::fact_taken(EN),
                &day_words(photo.taken_at.as_deref().unwrap_or(&photo.created_at)),
                wire::RoomFactKind::Date,
            ),
            blocks::fact(
                &words::fact_type(EN),
                &format_name(&photo.media_type),
                wire::RoomFactKind::Text,
            ),
            blocks::fact(
                &words::fact_size(EN),
                &format_bytes(photo.size),
                wire::RoomFactKind::Text,
            ),
        ]);
        if let (Some(w), Some(h)) = (photo.width, photo.height) {
            facts.push(blocks::fact(
                &words::fact_dimensions(EN),
                &format!("{w} × {h}"),
                wire::RoomFactKind::Text,
            ));
        }
        if let Some(place_title) = photo.place_title.as_deref() {
            let mut f = blocks::fact(
                &words::fact_place(EN),
                place_title,
                wire::RoomFactKind::Address,
            );
            if let Some(pid) = photo.place_id.as_deref() {
                f = blocks::fact_actions(
                    &mut b.sel,
                    f,
                    "fact/place",
                    Some(Handler::Open(format!("photos/place/{pid}"))),
                    None,
                );
            }
            facts.push(f);
        }
        if let (Some(source_id), Some(source_title)) = (
            photo.edited_from.as_deref(),
            photo.edited_from_title.as_deref(),
        ) {
            let source = blocks::fact(
                &words::fact_edited_from(EN),
                source_title,
                wire::RoomFactKind::Text,
            );
            facts.push(blocks::fact_actions(
                &mut b.sel,
                source,
                "fact/edited-from",
                Some(Handler::Open(format!("photos/photo/{source_id}"))),
                None,
            ));
        }

        let mut details_blocks = vec![blocks::facts(facts)];

        if let Ok(rev) = b.run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &self.id),
        ) && let Some(head) = rev.rows.first()
            && head.count > 0
        {
            details_blocks.push(blocks::earlier_versions(
                &mut b.sel,
                &shared::versions_summary(EN, head.count as u64),
                u32::try_from(head.count).unwrap_or(u32::MAX),
                Handler::Open(format!("photos/photo/{}/versions", self.id)),
            ));
        }

        if let Ok(links) = b.run(&entity_reads::LINKED, &Args::new().text("id", &self.id)) {
            let mut linked_rows = Vec::new();
            for target_id in links.rows {
                if let Ok(meta) = b.run(
                    &entity_reads::META_BY_ID,
                    &Args::new().text("id", &target_id),
                ) && let Some(target) = meta.rows.into_iter().next()
                {
                    linked_rows.push(
                        blocks::row(
                            &mut b.sel,
                            &format!("linked/{}", target.id),
                            &target.title,
                            Handler::Tag(format!("open:{}:{}", target.kind, target.id)),
                        )
                        .menu(super::link_picker::unlink_menu(&mut b.sel, &target.id))
                        .build(),
                    );
                }
            }
            let add = blocks::action(
                &mut b.sel,
                "footer/linked/add",
                &shared::link_add(EN),
                "",
                Handler::Tag("link:add".to_owned()),
            );
            details_blocks.push(blocks::linked(
                &words::footer_linked(EN),
                linked_rows,
                Some(add),
            ));
        }

        if let Ok(backlinks) = b.run(
            &entity_reads::MENTIONED_IN,
            &Args::new().text("id", &self.id),
        ) && !backlinks.rows.is_empty()
        {
            let items: Vec<_> = backlinks
                .rows
                .iter()
                .map(|row| {
                    blocks::row(
                        &mut b.sel,
                        &format!("backlink/{}", row.id),
                        &row.title,
                        Handler::Open(format!("notes/note/{}", row.id)),
                    )
                    .build()
                })
                .collect();
            details_blocks.push(blocks::mentioned_in(&words::footer_mentioned(EN), items));
        }

        if let Some(label) = photo.arrived_label.as_deref() {
            let line = fill(&shared::origin_line(EN), &[("label", label)]);
            details_blocks.push(blocks::origin(&mut b.sel, &line, None));
        }

        let star_act = if photo.starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [&self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [&self.id] }),
            )
        };
        let mut trash = blocks::menu_item(
            &mut b.sel,
            "viewer/menu/trash",
            &shared::trash_move(EN),
            Handler::Tag("trash".to_owned()),
        );
        trash.destructive = true;
        let star_label = if photo.starred {
            words::menu_unstar(EN)
        } else {
            words::menu_star(EN)
        };
        let mut menu_items = vec![
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/star",
                &star_label,
                Handler::Act(star_act.clone()),
            ),
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/details",
                &words::menu_details(EN),
                Handler::Tag("details:toggle".to_owned()),
            ),
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/organize",
                &shared::organize(EN),
                Handler::Open(super::organize::route(std::slice::from_ref(&self.id))),
            ),
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/slideshow",
                &words::menu_slideshow(EN),
                Handler::Open(format!("photos/slideshow/{}", self.id)),
            ),
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/album",
                &words::menu_add_to_album(EN),
                Handler::Open(format!("photos/photo/{}/albums", self.id)),
            ),
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/place",
                &words::menu_set_place(EN),
                Handler::Open(format!("photos/photo/{}/place", self.id)),
            ),
        ];
        if photo.form == "photo" {
            menu_items.push(blocks::menu_item(
                &mut b.sel,
                "viewer/menu/edited-copy",
                &words::edited_copy_action(EN),
                Handler::Tag("edited-copy".to_owned()),
            ));
        }
        menu_items.extend([
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/download",
                &words::menu_download(EN),
                Handler::Tag("download".to_owned()),
            ),
            trash,
        ]);
        let menu = blocks::menu(
            "viewer/menu",
            vec![blocks::menu_section("", menu_items)],
            &mut b.sel,
        );

        let mut current = blocks::media(
            &mut b.sel,
            "viewer/media",
            media_kind(&photo.form),
            wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                hue_key: "photos".to_owned(),
            },
            Handler::Tag("details:toggle".to_owned()),
        );
        current.aspect_milli = aspect_milli(photo.width, photo.height);
        current.duration_label = format_duration(photo.duration_s);

        let mut toolbar = vec![
            wire::RoomPhotoVerb {
                action: Some(blocks::action(
                    &mut b.sel,
                    "viewer/verb/star",
                    &star_label,
                    "Star",
                    Handler::Act(star_act.clone()),
                )),
                on: photo.starred,
            },
            wire::RoomPhotoVerb {
                action: Some(blocks::action(
                    &mut b.sel,
                    "viewer/verb/info",
                    &words::verb_info(EN),
                    "Info",
                    Handler::Tag("details:toggle".to_owned()),
                )),
                on: self.details_open,
            },
        ];
        if photo.form == "photo" {
            toolbar.push(wire::RoomPhotoVerb {
                action: Some(blocks::action(
                    &mut b.sel,
                    "viewer/verb/edit",
                    &words::verb_edit(EN),
                    "Pencil",
                    Handler::Tag("edited-copy".to_owned()),
                )),
                on: false,
            });
        }
        toolbar.push(wire::RoomPhotoVerb {
            action: Some(blocks::destructive(
                &mut b.sel,
                "viewer/verb/trash",
                &shared::trash_move(EN),
                "Trash",
                Handler::Tag("trash".to_owned()),
            )),
            on: false,
        });

        let tile_selector_id = format!("tile/{}", self.id);
        b.sel
            .on(&tile_selector_id, Handler::Tag("photo:page".to_owned()));
        let viewer = wire::RoomPhotoViewer {
            tile_selector_id,
            index: u32::try_from(pos).unwrap_or(u32::MAX),
            count: u32::try_from(count).unwrap_or(u32::MAX),
            current: Some(current),
            previous_ref: previous_ref.unwrap_or_default(),
            next_ref: next_ref.unwrap_or_default(),
            menu: Some(menu.clone()),
            details: details_blocks,
            details_open: self.details_open,
            slideshow: false,
            toolbar,
            title: String::new(),
            subtitle: String::new(),
            close_selector_id: String::new(),
        };

        let raw = photo.taken_at.as_deref().unwrap_or(&photo.created_at);
        let local = b.door.wall_time(raw).unwrap_or_else(|| raw.to_owned());
        let stamp = local.as_str();
        let page_title = stamp_date(short_day(stamp));
        let mut stamp_line = vec![civil::clock(stamp)];
        stamp_line.extend(photo.place_title.clone());
        let stamp_line = stamp_line
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");

        let mut built = room(wire::RoomKind::PushedPage, &self.key())
            .title(&page_title)
            .back(&mut b.sel, &words::title(EN))
            .menu_key(&mut b.sel, "header/more", &words::menu_more(EN), menu)
            .build();
        let close_selector_id = built
            .header
            .as_ref()
            .and_then(|header| header.back.as_ref())
            .map(|back| back.selector_id.clone())
            .unwrap_or_default();
        let viewer = wire::RoomPhotoViewer {
            title: page_title,
            subtitle: stamp_line,
            close_selector_id,
            ..viewer
        };
        built.state = Some(wire::room::State::Ready(wire::RoomReady {
            blocks: vec![blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections: Vec::new(),
                next_page_selector_id: String::new(),
                viewer: Some(viewer),
            })],
        }));
        built
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "photo:page"
            && let Input::Canvas(wire::room_canvas_event::Kind::PhotoPage(page)) = input
        {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            let id = match photo_at_position(&reader, page.index as usize) {
                Ok(Some(id)) => id,
                Ok(None) => return Outcome::refuse(&words::not_found(EN)),
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            if id != self.id {
                return Outcome::replace(&format!("photos/photo/{id}"));
            }
            return Outcome::default();
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if tag == "link:add" {
            return Outcome::push(&format!("photos/photo/{}/link", self.id));
        }
        if tag == "edited-copy" {
            return Outcome::push(&format!("photos/photo/{}/edited-copy", self.id));
        }
        match tag {
            "details:toggle" => {
                self.details_open = !self.details_open;
                Outcome::default()
            }
            "download" => {
                let reader = match e.door.reader() {
                    Ok(reader) => reader,
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                let photo = match reader.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                let Some(photo) = photo else {
                    return Outcome::refuse(&words::not_found(EN));
                };
                super::export::download_original(e, &photo.blob)
            }
            "trash" => {
                let act = Act::new("entity.trash", json!({ "ids": [&self.id] }));
                match e.door.act(&act) {
                    Ok(done) => {
                        let mut out = Outcome::done(&done.sentence, done.undo);
                        out.nav = super::screen::Nav::Pop;
                        out
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct SlideshowStage {
    id: String,
}

struct EditedCopyPage {
    source_id: String,
}

impl RoomScreen for EditedCopyPage {
    fn key(&self) -> String {
        format!("photos/photo/{}/edited-copy", self.source_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let photo = match b.run(&reads::BY_ID, &Args::new().text("id", &self.source_id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::edited_copy_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::edited_copy_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(&mut b.sel, &words::not_found(EN), &shared::kit_done(EN))
                .build();
        };
        if photo.form != "photo" {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::edited_copy_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::prose(&words::edited_copy_source_invalid(EN))])
                .build();
        }
        let action = blocks::row(
            &mut b.sel,
            "edited-copy/choose",
            &words::edited_copy_choose(EN),
            Handler::Tag("choose".to_owned()),
        )
        .into_block();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::edited_copy_title(EN))
            .subtitle(&photo.title)
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![blocks::prose(&words::edited_copy_body(EN)), action])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(mut outcome) = super::attachments::handle(e, tag, input) {
            if outcome
                .status
                .as_ref()
                .is_some_and(|status| !status.refused)
            {
                outcome.nav = super::screen::Nav::Pop;
            }
            return outcome;
        }
        if tag == "choose" {
            return super::attachments::ask("edited", &self.source_id);
        }
        Outcome::default()
    }
}

impl RoomScreen for SlideshowStage {
    fn key(&self) -> String {
        format!("photos/slideshow/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let detail = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::Stage, &self.key())
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = detail else {
            return room(wire::RoomKind::Stage, &self.key())
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::not_found(EN),
                    "",
                    None,
                )])
                .build();
        };
        let (previous_ref, next_ref, index, count) = match photo_position(b, &self.id) {
            Ok(position) => position,
            Err(refused) => {
                return room(wire::RoomKind::Stage, &self.key())
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut current = blocks::media(
            &mut b.sel,
            "stage/media",
            media_kind(&photo.form),
            wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                hue_key: "photos".to_owned(),
            },
            Handler::Back,
        );
        current.aspect_milli = aspect_milli(photo.width, photo.height);
        current.caption = photo.title;
        current.duration_label = format_duration(photo.duration_s);
        let tile_selector_id = format!("tile/{}", self.id);
        b.sel
            .on(&tile_selector_id, Handler::Tag("photo:page".to_owned()));
        let grid = blocks::photo_grid(wire::RoomPhotoGrid {
            zoom: wire::RoomPhotoZoom::Unspecified as i32,
            sections: Vec::new(),
            next_page_selector_id: String::new(),
            viewer: Some(wire::RoomPhotoViewer {
                tile_selector_id,
                index: u32::try_from(index).unwrap_or(u32::MAX),
                count: u32::try_from(count).unwrap_or(u32::MAX),
                current: Some(current),
                previous_ref: previous_ref.unwrap_or_default(),
                next_ref: next_ref.unwrap_or_default(),
                menu: None,
                details: Vec::new(),
                details_open: false,
                slideshow: true,
                toolbar: Vec::new(),
                title: String::new(),
                subtitle: String::new(),
                close_selector_id: String::new(),
            }),
        });
        room(wire::RoomKind::Stage, &self.key())
            .ready(vec![grid])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "photo:page"
            && let Input::Canvas(wire::room_canvas_event::Kind::PhotoPage(page)) = input
        {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            let id = match photo_at_position(&reader, page.index as usize) {
                Ok(Some(id)) => id,
                Ok(None) => return Outcome::refuse(&words::not_found(EN)),
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            if id != self.id {
                return Outcome::replace(&format!("photos/slideshow/{id}"));
            }
        }
        Outcome::default()
    }
}

struct PickAlbumForPhoto {
    photo_id: String,
}

impl RoomScreen for PickAlbumForPhoto {
    fn key(&self) -> String {
        format!("photos/photo/{}/albums", self.photo_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let albums = b
            .run(&reads::ALBUMS, &Args::new())
            .map(|a| a.rows)
            .unwrap_or_default();
        let mut content = Vec::new();
        if albums.is_empty() {
            content.push(blocks::empty(
                glyph("Layers", "photos"),
                &words::empty_albums_title(EN),
                &words::empty_albums_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = albums
                .iter()
                .map(|album| {
                    blocks::row(
                        &mut b.sel,
                        &format!("album/{}", album.id),
                        &album.title,
                        Handler::Tag(format!("add:{}", album.id)),
                    )
                    .mark(blocks::glyph_mark("Layers", "photos"))
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/albums", &words::section_albums(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_to_album(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(album_id) = tag.strip_prefix("add:") {
            let act = Act::new(
                "edge.add",
                json!({ "from": album_id, "rel": "contains", "to": self.photo_id }),
            );
            return match e.door.act(&act) {
                Ok(done) => committed_pop(done, &words::added_to_album(EN)),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct PickPlaceForPhoto {
    photo_id: String,
    expected_rev: Option<i64>,
}

impl RoomScreen for PickPlaceForPhoto {
    fn key(&self) -> String {
        format!("photos/photo/{}/place", self.photo_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.expected_rev.is_none() {
            match b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.photo_id),
            ) {
                Ok(answer) => self.expected_rev = answer.rows.first().map(|head| head.seq),
                Err(_) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::menu_set_place(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        if self.expected_rev.is_none() {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::menu_set_place(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        }
        let places = b
            .run(&reads::PLACES, &Args::new())
            .map(|a| a.rows)
            .unwrap_or_default();
        let mut content = Vec::new();
        if places.is_empty() {
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::empty_places_title(EN),
                &words::empty_places_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = places
                .iter()
                .map(|place| {
                    blocks::row(
                        &mut b.sel,
                        &format!("place/{}", place.id),
                        &place.title,
                        Handler::Tag(format!("set:{}", place.id)),
                    )
                    .mark(blocks::glyph_mark("MapPin", "photos"))
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/places", &words::section_places(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::menu_set_place(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(place_id) = tag.strip_prefix("set:") {
            let Some(expected_rev) = self.expected_rev else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let act = Act::new(
                "photo.set_place",
                json!({
                    "id": self.photo_id,
                    "place_id": place_id,
                    "expected_rev": expected_rev,
                }),
            );
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct AlbumDetail {
    id: String,
    loaded: usize,
}

impl RoomScreen for AlbumDetail {
    fn key(&self) -> String {
        format!("photos/album/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let meta = match b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::section_albums(EN))
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(album) = meta else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::section_albums(EN))
                .back(&mut b.sel, &words::collections_title(EN))
                .ready(vec![blocks::empty(
                    glyph("Layers", "photos"),
                    &words::album_not_found(EN),
                    "",
                    None,
                )])
                .build();
        };
        let kept = match kept_album_ids(b.door) {
            Ok(kept) => kept.contains(&self.id),
            Err(_) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::section_albums(EN))
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        let members = match reload_pages(
            b,
            &reads::ALBUM_MEMBERS,
            Args::new().text("album", &self.id),
            self.loaded,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&album.title)
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let add_route = format!("photos/album/{}/add", self.id);
        let count_str = words::photos_count(EN, members.rows.len() as u64);
        let mut content = Vec::new();
        let keep_selector = b.sel.on(
            "album/keep-originals",
            Handler::Tag("album:keep-originals".to_owned()),
        );
        let keep_field = wire::RoomField {
            selector_id: keep_selector,
            label: words::keep_photos_on_phone(EN),
            hint: words::kept_out_of_free_up_space(EN),
            input: Some(wire::room_field::Input::Toggle(wire::RoomToggle {
                on: kept,
            })),
            ..wire::RoomField::default()
        };
        content.push(blocks::block(wire::room_block::Kind::Form(
            wire::RoomForm {
                fields: vec![keep_field],
                ..wire::RoomForm::default()
            },
        )));
        if members.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_to_album(EN),
                "Plus",
                Handler::Open(add_route.clone()),
            );
            content.push(blocks::empty(
                glyph("Image", "photos"),
                &words::empty_album_title(EN),
                &words::empty_album_body(EN),
                Some(add),
            ));
        } else {
            let today = b.door.today();
            let sections = build_photo_sections(
                &mut b.sel,
                &members.rows,
                wire::RoomPhotoZoom::All,
                &today,
                false,
                |_| false,
            );
            let next_page = if members.next.is_some() {
                b.sel.on("grid/more", Handler::NextPage("grid".to_owned()))
            } else {
                String::new()
            };
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
            }));
        }

        let mut trash = blocks::menu_item(
            &mut b.sel,
            "header/menu/trash",
            &shared::trash_move(EN),
            Handler::Open(format!("photos/album/{}/trash-confirm", self.id)),
        );
        trash.destructive = true;
        let menu = blocks::menu(
            "header/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "header/menu/add",
                        &words::add_to_album(EN),
                        Handler::Open(add_route),
                    ),
                    trash,
                ],
            )],
            &mut b.sel,
        );

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&album.title)
            .subtitle(&count_str)
            .back(&mut b.sel, &words::collections_title(EN))
            .menu_key(&mut b.sel, "header/more", &words::menu_more(EN), menu)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "album:keep-originals"
            && let Input::Flag(keep) = input
        {
            return match set_album_kept(e.door, &self.id, *keep) {
                Ok(()) => Outcome::default(),
                Err(_) => Outcome::refuse(&shared::read_failed(EN)),
            };
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct AddPhotosToAlbum {
    album_id: String,
}

impl RoomScreen for AddPhotosToAlbum {
    fn key(&self) -> String {
        format!("photos/album/{}/add", self.album_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let library = b
            .run(&reads::LIBRARY_GRID, &Args::new())
            .map(|a| a.rows)
            .unwrap_or_default();
        let mut content = Vec::new();
        if library.is_empty() {
            content.push(blocks::empty(
                glyph("Image", "photos"),
                &words::empty_library_title(EN),
                &words::empty_library_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = library
                .iter()
                .map(|photo| {
                    let label = if photo.title.is_empty() {
                        day_words(&photo.at)
                    } else {
                        photo.title.clone()
                    };
                    blocks::row(
                        &mut b.sel,
                        &format!("pick/{}", photo.id),
                        &label,
                        Handler::Tag(format!("add:{}", photo.id)),
                    )
                    .mark(blocks::thumb_mark(&photo.id, &label, "photos"))
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/photos", &words::section_photos(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_to_album(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if let Some(photo_id) = tag.strip_prefix("add:") {
            let act = Act::new(
                "edge.add",
                json!({ "from": self.album_id, "rel": "contains", "to": photo_id }),
            );
            return match e.door.act(&act) {
                Ok(done) => committed_pop(done, &words::added_to_album(EN)),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct NewAlbumForm {
    loaded_draft: bool,
    drafted: bool,
    error: Option<String>,
}

impl RoomScreen for NewAlbumForm {
    fn key(&self) -> String {
        NEW_ALBUM.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded_draft {
            self.loaded_draft = true;
            if let Some(key) = draft_key(b.door, "album")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(val) = serde_json::from_str::<Value>(&raw)
                && let Some(name) = val
                    .get("fields")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
            {
                b.ui.fields.get_or("name", name);
                self.drafted = !name.trim().is_empty();
            }
        }
        let mut field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_album_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required()
        .focused();
        if let Some(err) = &self.error {
            field = field.error(err);
        }
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let name_val = b.ui.fields.value("name").unwrap_or("");
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: !name_val.trim().is_empty(),
                dirty: !name_val.is_empty(),
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::form(vec![field.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, NEW_ALBUM)
            .title(&words::new_album_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "name" {
            let name = e.ui.fields.value("name").unwrap_or("").to_owned();
            let Some(key) = draft_key(e.door, "album") else {
                return Outcome::default();
            };
            if name.trim().is_empty() {
                let _ = e.door.device_delete(&key);
                self.drafted = false;
            } else {
                let record = json!({
                    "v": 1,
                    "kind": "album",
                    "fields": {"route": NEW_ALBUM, "name": name},
                    "saved_at": e.door.now_ms(),
                });
                self.drafted = e.door.device_put(&key, &record.to_string()).is_ok();
            }
            return Outcome::default();
        }
        if tag == "cancel" {
            if let Some(key) = draft_key(e.door, "album") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_name_required(EN));
                return Outcome::default();
            }
            let id = mint_uuid_v7(e.door.now_ms());
            let act = Act::new(
                "container.create",
                json!({ "id": id, "kind": "album", "title": name }),
            );
            return match e.door.act(&act) {
                Ok(done) => {
                    if let Some(key) = draft_key(e.door, "album") {
                        let _ = e.door.device_delete(&key);
                    }
                    committed_pop(done, &words::album_created(EN))
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct TrashAlbumConfirm {
    id: String,
}

impl RoomScreen for TrashAlbumConfirm {
    fn key(&self) -> String {
        format!("photos/album/{}/trash-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| shared::trash_untitled(EN));
        // N12: albums never take their members on delete.
        let body = fill(&words::trash_album_body(EN), &[("title", &title)]);
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::trash_album_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::trash_album_confirm(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::trash_album_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] }));
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct Collections;

impl RoomScreen for Collections {
    fn key(&self) -> String {
        COLLECTIONS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = b
            .run(&reads::SHELF_COUNTS, &Args::new())
            .and_then(|shelves| {
                let albums = b.run(&reads::ALBUMS, &Args::new())?;
                let counts = b.run(&reads::ALBUM_COUNTS, &Args::new())?;
                Ok((shelves.rows, albums.rows, counts.rows))
            });
        let (shelves, albums, album_counts) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, COLLECTIONS)
                    .title(&words::collections_title(EN))
                    .band(photos_band(b, COLLECTIONS))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let count_of = |rows: &[centraid_domain::apps::Held], key: &str| {
            rows.iter()
                .find(|row| row.kind == key)
                .map_or(0, |row| row.count)
        };
        let pinned = [
            (
                "starred",
                words::filter_starred(EN),
                glyph("Star", "photos"),
                SHELF_STARRED,
            ),
            (
                "video",
                words::filter_videos(EN),
                glyph("Video", "photos"),
                SHELF_VIDEOS,
            ),
            (
                "place",
                words::places_title(EN),
                glyph("MapPin", "photos"),
                PLACES,
            ),
        ]
        .into_iter()
        .map(|(key, title, mark, route)| {
            shelf(
                &mut b.sel,
                &format!("shelf/{key}"),
                &title,
                count_of(&shelves, key),
                None,
                mark,
                Handler::Open(route.to_owned()),
            )
        })
        .collect();
        let mut content = vec![
            blocks::section(&mut b.sel, "section/pinned", &words::section_pinned(EN))
                .style(wire::RoomSectionStyle::Title)
                .blocks(vec![blocks::photo_shelves(pinned)])
                .into_block(),
        ];

        let new_album = blocks::action(
            &mut b.sel,
            "albums/new",
            &words::add_album(EN),
            "Plus",
            Handler::Open(NEW_ALBUM.to_owned()),
        );
        let album_block = if albums.is_empty() {
            blocks::empty(
                glyph("Layers", "photos"),
                &words::empty_albums_title(EN),
                &words::empty_albums_body(EN),
                None,
            )
        } else {
            blocks::photo_shelves(
                albums
                    .iter()
                    .map(|album| {
                        shelf(
                            &mut b.sel,
                            &format!("album/{}", album.id),
                            &album.title,
                            count_of(&album_counts, &album.id),
                            album.cover.as_deref(),
                            glyph("Layers", "photos"),
                            Handler::Open(format!("photos/album/{}", album.id)),
                        )
                    })
                    .collect(),
            )
        };
        content.push(
            blocks::section(&mut b.sel, "section/albums", &words::section_albums(EN))
                .style(wire::RoomSectionStyle::Title)
                .trailing(new_album)
                .blocks(vec![album_block])
                .into_block(),
        );

        let utilities = vec![
            blocks::row(
                &mut b.sel,
                "utility/trash",
                &shared::trash_entry(EN),
                Handler::Open(TRASH.to_owned()),
            )
            .meta(&shared::trash_entry_meta(EN))
            .mark(blocks::glyph_mark("Trash", "slate"))
            .into_block(),
            blocks::row(
                &mut b.sel,
                "utility/export",
                &words::more_export(EN),
                Handler::Tag("more:export".to_owned()),
            )
            .mark(blocks::glyph_mark("Upload", "slate"))
            .into_block(),
        ];
        content.push(
            blocks::section(
                &mut b.sel,
                "section/utilities",
                &words::section_utilities(EN),
            )
            .style(wire::RoomSectionStyle::Title)
            .blocks(utilities)
            .into_block(),
        );

        let band = photos_band(b, COLLECTIONS);
        room(wire::RoomKind::AppPlace, COLLECTIONS)
            .title(&words::collections_title(EN))
            .band(band)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        handle_more_or_nav(e, tag).unwrap_or_default()
    }
}

/// One shelf card: its cover when it has one, else its glyph; "Empty" for nothing.
fn shelf(
    sel: &mut Sel,
    id: &str,
    title: &str,
    count: i64,
    cover: Option<&str>,
    mark: wire::RoomGlyph,
    handler: Handler,
) -> wire::RoomPhotoShelf {
    let count_label = if count == 0 {
        words::count_empty(EN)
    } else {
        count.to_string()
    };
    wire::RoomPhotoShelf {
        selector_id: sel.on(id, handler),
        title: title.to_owned(),
        a11y_label: format!("{title}, {count_label}"),
        count_label,
        cover: cover.map(|reference| wire::RoomThumb {
            r#ref: reference.to_owned(),
            alt: title.to_owned(),
            hue_key: "photos".to_owned(),
        }),
        glyph: Some(mark),
    }
}

#[derive(Clone, Copy)]
enum Shelf {
    Starred,
    Videos,
}

/// A pinned shelf opened from Collections: the starred photos, or the videos, as a grid.
struct ShelfPage {
    shelf: Shelf,
    loaded: usize,
}

impl ShelfPage {
    fn new(shelf: Shelf) -> Self {
        Self { shelf, loaded: 50 }
    }
}

impl RoomScreen for ShelfPage {
    fn key(&self) -> String {
        match self.shelf {
            Shelf::Starred => SHELF_STARRED,
            Shelf::Videos => SHELF_VIDEOS,
        }
        .to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let (title, answer) = match self.shelf {
            Shelf::Starred => (
                words::filter_starred(EN),
                reload_pages(b, &reads::STARRED, Args::new(), self.loaded),
            ),
            Shelf::Videos => (
                words::filter_videos(EN),
                reload_pages(
                    b,
                    &reads::BY_FORM,
                    Args::new().text("form", "video"),
                    self.loaded,
                ),
            ),
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &key)
                    .title(&title)
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let content = if answer.rows.is_empty() {
            vec![blocks::empty(
                glyph("Image", "photos"),
                &words::empty_filtered_photos(EN),
                "",
                None,
            )]
        } else {
            let today = b.door.today();
            let sections = build_photo_sections(
                &mut b.sel,
                &answer.rows,
                wire::RoomPhotoZoom::All,
                &today,
                false,
                |_| false,
            );
            let next_page = if answer.next.is_some() {
                b.sel.on("grid/more", Handler::NextPage("grid".to_owned()))
            } else {
                String::new()
            };
            vec![blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
            })]
        };
        room(wire::RoomKind::PushedPage, &key)
            .title(&title)
            .back(&mut b.sel, &words::collections_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PlacesList {
    loaded: usize,
}

impl Default for PlacesList {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for PlacesList {
    fn key(&self) -> String {
        PLACES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match reload_pages(b, &reads::PLACES, Args::new(), self.loaded) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, PLACES)
                    .title(&words::places_title(EN))
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_place(EN),
                "Plus",
                Handler::Open(NEW_PLACE.to_owned()),
            );
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::empty_places_title(EN),
                &words::empty_places_body(EN),
                Some(add),
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|place| {
                    let id = &place.id;
                    let meta = place
                        .locality
                        .as_deref()
                        .or(place.address.as_deref())
                        .unwrap_or("");
                    let menu = blocks::menu(
                        &format!("place/{id}/menu"),
                        vec![blocks::menu_section(
                            "",
                            vec![
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("place/{id}/menu/open"),
                                    &shared::kit_open(EN),
                                    Handler::Open(format!("photos/place/{id}")),
                                ),
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("place/{id}/menu/rename"),
                                    &words::menu_rename(EN),
                                    Handler::Open(format!("photos/place/{id}/rename")),
                                ),
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("place/{id}/menu/merge"),
                                    &words::menu_merge(EN),
                                    Handler::Open(format!("photos/place/{id}/merge")),
                                ),
                            ],
                        )],
                        &mut b.sel,
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("place/{id}"),
                        &place.title,
                        Handler::Open(format!("photos/place/{id}")),
                    )
                    .meta(meta)
                    .mark(blocks::glyph_mark("MapPin", "photos"))
                    .menu(menu)
                    .into_block()
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/places", &words::section_places(EN))
                .blocks(rows);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/places/more");
            }
            content.push(sec.into_block());
        }

        room(wire::RoomKind::PushedPage, PLACES)
            .title(&words::places_title(EN))
            .back(&mut b.sel, &words::collections_title(EN))
            .key(
                &mut b.sel,
                "header/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_place(EN),
                Handler::Open(NEW_PLACE.to_owned()),
            )
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(out) = handle_more_or_nav(e, tag) {
            return out;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PlaceDetail {
    id: String,
}

impl RoomScreen for PlaceDetail {
    fn key(&self) -> String {
        format!("photos/place/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let place = match b.run(&reads::PLACE_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::places_title(EN))
                    .back(&mut b.sel, &words::places_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(place) = place else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::places_title(EN))
                .back(&mut b.sel, &words::places_title(EN))
                .ready(vec![blocks::empty(
                    glyph("MapPin", "photos"),
                    &words::place_not_found(EN),
                    "",
                    None,
                )])
                .build();
        };

        let photos = b
            .run(
                &reads::AT_PLACE_PHOTOS,
                &Args::new().text("place", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let events = b
            .run(
                &reads::AT_PLACE_EVENTS,
                &Args::new().text("place", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let workouts = b
            .run(
                &reads::AT_PLACE_WORKOUTS,
                &Args::new().text("place", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        let touches = b
            .run(
                &reads::AT_PLACE_TOUCHES,
                &Args::new().text("place", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();

        let mut content = Vec::new();
        let mut facts = Vec::new();
        if let Some(addr) = place.address.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::fact_address(EN),
                addr,
                wire::RoomFactKind::Address,
            ));
        }
        if let Some(loc) = place.locality.as_deref().filter(|s| !s.is_empty()) {
            facts.push(blocks::fact(
                &words::fact_locality(EN),
                loc,
                wire::RoomFactKind::Text,
            ));
        }
        if !facts.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/details", &words::section_details(EN))
                    .block(blocks::facts(facts))
                    .into_block(),
            );
        }

        if photos.is_empty() && events.is_empty() && workouts.is_empty() && touches.is_empty() {
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::empty_place_title(EN),
                &words::empty_place_body(EN),
                None,
            ));
        } else {
            if !photos.is_empty() {
                let rows: Vec<_> = photos
                    .iter()
                    .map(|p| {
                        let label = if p.title.is_empty() {
                            day_words(&p.at)
                        } else {
                            p.title.clone()
                        };
                        blocks::row(
                            &mut b.sel,
                            &format!("photo/{}", p.id),
                            &label,
                            Handler::Open(format!("photos/photo/{}", p.id)),
                        )
                        .meta(&day_words(&p.at))
                        .mark(blocks::thumb_mark(&p.id, &label, "photos"))
                        .into_block()
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/photos", &words::section_photos(EN))
                        .blocks(rows)
                        .into_block(),
                );
            }
            if !events.is_empty() {
                let rows: Vec<_> = events
                    .iter()
                    .map(|ev| {
                        blocks::row(
                            &mut b.sel,
                            &format!("event/{}", ev.id),
                            &ev.title,
                            Handler::Open(format!("calendar/event/{}", ev.id)),
                        )
                        .meta(&day_words(&ev.at))
                        .mark(blocks::glyph_mark("Calendar", "calendar"))
                        .into_block()
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/events", &words::section_events(EN))
                        .blocks(rows)
                        .into_block(),
                );
            }
            if !workouts.is_empty() {
                let rows: Vec<_> = workouts
                    .iter()
                    .map(|w| {
                        blocks::row(
                            &mut b.sel,
                            &format!("workout/{}", w.id),
                            &w.title,
                            Handler::Open(format!("health/workout/{}", w.id)),
                        )
                        .meta(&day_words(&w.at))
                        .mark(blocks::glyph_mark("Activity", "health"))
                        .into_block()
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/workouts", &words::section_workouts(EN))
                        .blocks(rows)
                        .into_block(),
                );
            }
            if !touches.is_empty() {
                let rows: Vec<_> = touches
                    .iter()
                    .map(|t| {
                        blocks::still_row(&mut b.sel, &format!("touch/{}", t.id), &t.title)
                            .meta(&day_words(&t.at))
                            .mark(blocks::glyph_mark("Users", "people"))
                            .into_block()
                    })
                    .collect();
                content.push(
                    blocks::section(&mut b.sel, "section/touches", &words::section_touches(EN))
                        .blocks(rows)
                        .into_block(),
                );
            }
        }

        let menu = blocks::menu(
            "header/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "header/menu/rename",
                        &words::menu_rename(EN),
                        Handler::Open(format!("photos/place/{}/rename", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "header/menu/merge",
                        &words::menu_merge(EN),
                        Handler::Open(format!("photos/place/{}/merge", self.id)),
                    ),
                ],
            )],
            &mut b.sel,
        );

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&place.title)
            .back(&mut b.sel, &words::places_title(EN))
            .menu_key(&mut b.sel, "header/more", &words::menu_more(EN), menu)
            .ready(content)
            .build()
    }
}

#[derive(Default)]
struct NewPlaceForm {
    loaded: bool,
    drafted: bool,
    error: Option<String>,
}

impl NewPlaceForm {
    fn persist_draft(&mut self, e: &Event<'_>) {
        let name = e.ui.fields.value("name").unwrap_or("").to_owned();
        let address = e.ui.fields.value("address").unwrap_or("").to_owned();
        let Some(key) = draft_key(e.door, "place") else {
            return;
        };
        if name.trim().is_empty() && address.trim().is_empty() {
            let _ = e.door.device_delete(&key);
            self.drafted = false;
            return;
        }
        let record = json!({
            "v": 1,
            "kind": "place",
            "fields": {"route": NEW_PLACE, "name": name, "address": address},
            "saved_at": e.door.now_ms(),
        });
        self.drafted = e.door.device_put(&key, &record.to_string()).is_ok();
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key(door, "place") {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }
}

impl RoomScreen for NewPlaceForm {
    fn key(&self) -> String {
        NEW_PLACE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            self.loaded = true;
            if let Some(key) = draft_key(b.door, "place")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.get("v").and_then(Value::as_i64) == Some(1)
                && value.get("kind").and_then(Value::as_str) == Some("place")
                && let Some(fields) = value.get("fields").and_then(Value::as_object)
            {
                if let Some(name) = fields.get("name").and_then(Value::as_str) {
                    b.ui.fields.get_or("name", name);
                }
                if let Some(address) = fields.get("address").and_then(Value::as_str) {
                    b.ui.fields.get_or("address", address);
                }
                self.drafted =
                    b.ui.fields
                        .value("name")
                        .is_some_and(|name| !name.trim().is_empty())
                        || b.ui
                            .fields
                            .value("address")
                            .is_some_and(|address| !address.trim().is_empty());
            }
        }
        let mut name_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_place_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required()
        .focused();
        if let Some(err) = &self.error {
            name_field = name_field.error(err);
        }
        let addr_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "address",
            &words::field_place_address(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        );
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let name_val = b.ui.fields.value("name").unwrap_or("");
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: !name_val.trim().is_empty(),
                dirty: !name_val.is_empty(),
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::form(
            vec![name_field.build(), addr_field.build()],
            Vec::new(),
            Save::Explicit(save),
        );
        room(wire::RoomKind::Sheet, NEW_PLACE)
            .title(&words::new_place_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "name" || tag == "address" {
            self.persist_draft(e);
            return Outcome::default();
        }
        if tag == "cancel" {
            self.clear_draft(e.door);
            return Outcome::pop();
        }
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_name_required(EN));
                return Outcome::default();
            }
            let addr = e.ui.fields.value("address").unwrap_or("").trim().to_owned();
            let id = mint_uuid_v7(e.door.now_ms());
            let mut input = json!({ "id": id, "title": name });
            if !addr.is_empty() {
                input["address"] = json!(addr);
            }
            return match e.door.act(&Act::new("place.add", input)) {
                Ok(done) => {
                    self.clear_draft(e.door);
                    committed_pop(done, &words::place_created(EN))
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct RenamePlaceForm {
    id: String,
    initialized: bool,
    error: Option<String>,
}

impl RenamePlaceForm {
    fn new(id: String) -> Self {
        Self {
            id,
            initialized: false,
            error: None,
        }
    }
}

impl RoomScreen for RenamePlaceForm {
    fn key(&self) -> String {
        format!("photos/place/{}/rename", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.initialized {
            self.initialized = true;
            if let Ok(answer) = b.run(&reads::PLACE_BY_ID, &Args::new().text("id", &self.id))
                && let Some(place) = answer.rows.into_iter().next()
            {
                b.ui.fields.get_or("name", &place.title);
            }
        }
        let mut field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_place_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required()
        .focused();
        if let Some(err) = &self.error {
            field = field.error(err);
        }
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let name_val = b.ui.fields.value("name").unwrap_or("");
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: !name_val.trim().is_empty(),
                dirty: true,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Back,
            },
        );
        let block = form::form(vec![field.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::rename_place_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "save" {
            let name = e.ui.fields.value("name").unwrap_or("").trim().to_owned();
            if name.is_empty() {
                self.error = Some(words::field_name_required(EN));
                return Outcome::default();
            }
            let act = Act::new("entity.retitle", json!({ "id": self.id, "title": name }));
            return match e.door.act(&act) {
                Ok(done) => committed_pop(done, &words::place_renamed(EN)),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct MergePlacePick {
    id: String,
}

impl RoomScreen for MergePlacePick {
    fn key(&self) -> String {
        format!("photos/place/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(&reads::PLACE_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|p| p.title)
            .unwrap_or_default();
        let places = b
            .run(&reads::PLACES, &Args::new())
            .map(|a| a.rows)
            .unwrap_or_default();
        let others: Vec<_> = places.into_iter().filter(|p| p.id != self.id).collect();
        let mut content = Vec::new();
        if others.is_empty() {
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::merge_empty_title(EN),
                &words::merge_empty_body(EN),
                None,
            ));
        } else {
            let heading = fill(&words::merge_pick_heading(EN), &[("title", &from_title)]);
            let rows: Vec<_> = others
                .iter()
                .map(|target| {
                    blocks::row(
                        &mut b.sel,
                        &format!("target/{}", target.id),
                        &target.title,
                        Handler::Open(format!("photos/place/{}/merge/{}", self.id, target.id)),
                    )
                    .mark(blocks::glyph_mark("MapPin", "photos"))
                    .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/targets", &heading)
                    .blocks(rows)
                    .into_block(),
            );
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::merge_place_title(EN))
            .back(&mut b.sel, &words::places_title(EN))
            .ready(content)
            .build()
    }
}

struct MergePlaceConfirm {
    from: String,
    into: String,
}

impl RoomScreen for MergePlaceConfirm {
    fn key(&self) -> String {
        format!("photos/place/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(&reads::PLACE_BY_ID, &Args::new().text("id", &self.from))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|p| p.title)
            .unwrap_or_default();
        let into_title = b
            .run(&reads::PLACE_BY_ID, &Args::new().text("id", &self.into))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|p| p.title)
            .unwrap_or_default();
        let body = fill(
            &words::merge_confirm_body(EN),
            &[("from", &from_title), ("into", &into_title)],
        );
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::merge_confirm_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::merge_confirm_action(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::merge_confirm_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new(
                "place.merge",
                json!({ "from": self.from, "into": self.into }),
            );
            return match e.door.act(&act) {
                Ok(_) => {
                    let mut out = Outcome::done(&words::place_merged(EN), false);
                    out.nav = super::screen::Nav::Replace(PLACES.to_owned());
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct FreeSpaceReview {
    pending: Option<Vec<wire::Releasable>>,
}

impl RoomScreen for FreeSpaceReview {
    fn key(&self) -> String {
        FREE_SPACE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !b.door.photo_delete_supported() {
            return room(wire::RoomKind::PushedPage, FREE_SPACE)
                .title(&words::free_up_space_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(
                    &mut b.sel,
                    &words::free_up_space_failed(EN),
                    &shared::kit_retry(EN),
                )
                .build();
        }
        let items = match releasable_batch(b.door) {
            Ok(items) => items,
            Err(_) => {
                return room(wire::RoomKind::PushedPage, FREE_SPACE)
                    .title(&words::free_up_space_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(
                        &mut b.sel,
                        &words::free_up_space_failed(EN),
                        &shared::kit_retry(EN),
                    )
                    .build();
            }
        };
        if items
            .iter()
            .any(|item| item.content_hash.len() != 32 || item.os_ref.is_empty())
        {
            return room(wire::RoomKind::PushedPage, FREE_SPACE)
                .title(&words::free_up_space_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(
                    &mut b.sel,
                    &words::free_up_space_failed(EN),
                    &shared::kit_retry(EN),
                )
                .build();
        }
        let unique: BTreeMap<Vec<u8>, u64> = items
            .iter()
            .map(|item| (item.content_hash.clone(), item.size))
            .collect();
        let Some(bytes) = unique
            .values()
            .try_fold(0_u64, |total, size| total.checked_add(*size))
        else {
            return room(wire::RoomKind::PushedPage, FREE_SPACE)
                .title(&words::free_up_space_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(
                    &mut b.sel,
                    &words::free_up_space_failed(EN),
                    &shared::kit_retry(EN),
                )
                .build();
        };
        let Ok(size) = i64::try_from(bytes) else {
            return room(wire::RoomKind::PushedPage, FREE_SPACE)
                .title(&words::free_up_space_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(
                    &mut b.sel,
                    &words::free_up_space_failed(EN),
                    &shared::kit_retry(EN),
                )
                .build();
        };
        let photo_count = items
            .iter()
            .map(|item| item.os_ref.split('#').next().unwrap_or(&item.os_ref))
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let content = if items.is_empty() {
            vec![blocks::empty(
                glyph("Image", "photos"),
                &words::free_up_space_empty(EN),
                &words::free_up_space_eligibility(EN),
                None,
            )]
        } else {
            let count = words::photos_count(EN, photo_count as u64);
            let size_label = format_bytes(size);
            let summary = fill(
                &words::free_up_space_batch(EN),
                &[("count", &count), ("size", &size_label)],
            );
            let action = blocks::action(
                &mut b.sel,
                "free-space/delete",
                &words::free_up_space_title(EN),
                "Trash",
                Handler::Tag("free-space:delete".to_owned()),
            );
            vec![
                blocks::hero(&words::free_up_space_title(EN))
                    .line(&words::free_up_space_eligibility(EN))
                    .line(&summary)
                    .primary(action)
                    .block(),
            ]
        };
        room(wire::RoomKind::PushedPage, FREE_SPACE)
            .title(&words::free_up_space_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let effect_result = tag == "photos:delete-originals";
        if !effect_result && tag != "free-space:delete" {
            return Outcome::default();
        }
        if effect_result {
            if !e.door.photo_delete_supported() {
                self.pending = None;
                return Outcome::refuse(&words::free_up_space_failed(EN));
            }
            let Input::Effect(result) = input else {
                return Outcome::default();
            };
            let Some(items) = self.pending.take() else {
                return Outcome::default();
            };
            return match &result.outcome {
                Some(wire::shell_effect_result::Outcome::Failed(failed)) if failed.cancelled => {
                    Outcome::default()
                }
                Some(wire::shell_effect_result::Outcome::PhotoDeleted(deleted)) => {
                    let Some(confirmed) = confirmed_deleted_items(&items, &deleted.os_refs) else {
                        return Outcome::refuse(&words::free_up_space_failed(EN));
                    };
                    let unique: BTreeMap<Vec<u8>, u64> = confirmed
                        .iter()
                        .map(|item| (item.content_hash.clone(), item.size))
                        .collect();
                    let Ok(expected) = u32::try_from(unique.len()) else {
                        return Outcome::refuse(&words::free_up_space_failed(EN));
                    };
                    let Some(bytes) = unique
                        .values()
                        .try_fold(0_u64, |total, size| total.checked_add(*size))
                    else {
                        return Outcome::refuse(&words::free_up_space_failed(EN));
                    };
                    let Ok(size) = i64::try_from(bytes) else {
                        return Outcome::refuse(&words::free_up_space_failed(EN));
                    };
                    match acknowledge_released(
                        e.door,
                        &confirmed.into_iter().cloned().collect::<Vec<_>>(),
                    ) {
                        Ok(recorded) if recorded == expected => {
                            let size_label = format_bytes(size);
                            let sentence =
                                fill(&words::free_up_space_done(EN), &[("size", &size_label)]);
                            Outcome::say(&sentence)
                        }
                        _ => Outcome::refuse(&words::free_up_space_failed(EN)),
                    }
                }
                _ => Outcome::refuse(&words::free_up_space_failed(EN)),
            };
        }
        if !e.door.photo_delete_supported() {
            self.pending = None;
            return Outcome::refuse(&words::free_up_space_failed(EN));
        }
        let items = match releasable_batch(e.door) {
            Ok(items) => items,
            Err(_) => return Outcome::refuse(&words::free_up_space_failed(EN)),
        };
        if items.is_empty() {
            return Outcome::say(&words::free_up_space_empty(EN));
        }
        if items
            .iter()
            .any(|item| item.content_hash.len() != 32 || item.os_ref.is_empty())
        {
            return Outcome::refuse(&words::free_up_space_failed(EN));
        }
        let requests = items
            .iter()
            .map(|item| wire::ShellPhotoDeleteItem {
                os_ref: item.os_ref.clone(),
                content_hash: item.content_hash.clone(),
                byte_size: item.size,
            })
            .collect();
        self.pending = Some(items);
        Outcome::effect(
            "photos:delete-originals",
            wire::shell_effect::Kind::PhotoDelete(wire::ShellPhotoDelete {
                items: requests,
                ..Default::default()
            }),
        )
    }
}

struct PhotosTrash {
    loaded: usize,
}

impl Default for PhotosTrash {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for PhotosTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match reload_pages(b, &reads::TRASH, Args::new(), self.loaded) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let count = answer.rows.len() as u64;
        let heading = if count == 0 {
            shared::trash_title(EN)
        } else {
            shared::trash_count(EN, count)
        };
        let mut content = Vec::new();
        if answer.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Trash", "photos"),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            ));
        } else {
            let rows: Vec<_> = answer
                .rows
                .iter()
                .map(|row| {
                    let title = if row.title.is_empty() {
                        shared::trash_untitled(EN)
                    } else {
                        row.title.clone()
                    };
                    let meta = format!(
                        "{} {} · {} {}",
                        shared::trash_deleted(EN),
                        day_words(&row.deleted_at),
                        shared::trash_erased(EN),
                        day_words(&row.purge_at)
                    );
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [&row.id] }))),
                        Handler::Open(format!("photos/trash/purge/{}", row.id)),
                    )
                })
                .collect();
            let empty_btn = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("photos/trash/empty".to_owned()),
            );
            let mut trash = blocks::trash(
                &heading,
                &shared::trash_entry_meta(EN),
                rows,
                Some(empty_btn),
            );
            if answer.next.is_some() {
                trash.next_page_selector_id = b
                    .sel
                    .on("trash/more", Handler::NextPage("trash".to_owned()));
            }
            content.push(blocks::trash_block(trash));
        }
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&heading)
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("photos/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let kind = match trashed_kind(b, &self.id) {
            Ok(kind) => kind,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&shared::trash_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(kind) = kind else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&shared::trash_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let noun = match kind.as_str() {
            "photo" => shared::trash_noun_photo(EN),
            "album" => shared::trash_noun_album(EN),
            "place" => shared::trash_noun_place(EN),
            _ => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&shared::trash_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        let title = fill(&shared::trash_purge_title(EN), &[("noun", &noun)]);
        let body = format!(
            "{} {}",
            shared::trash_purge_lead(EN),
            shared::trash_cannot_undo(EN)
        );
        // #1209: warn before deleting an original not confirmed held whole at a backup device.
        let warning = if originals_unbacked_up(b.door) {
            words::unbacked_up_warning_one(EN)
        } else {
            String::new()
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: &warning,
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new("entity.purge", json!({ "id": self.id }));
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, false);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "photos/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let warning = if originals_unbacked_up(b.door) {
            words::unbacked_up_empty_warning(EN)
        } else {
            String::new()
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: &warning,
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "confirm" {
            let act = Act::new(
                "entity.empty_trash",
                json!({ "kinds": ["photo", "album", "place"] }),
            );
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, false);
                    out.nav = super::screen::Nav::Pop;
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod free_space_tests {
    use super::*;

    struct ReadFailureDoor;

    impl Door for ReadFailureDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _act: &Act) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("viewer pagination does not act")
        }

        fn undo(&self) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("viewer pagination does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn reader(&self) -> Result<centraid_domain::read::Reader, super::super::door::Refused> {
            Err(super::super::door::Refused("read failed".to_owned()))
        }
    }

    #[test]
    fn viewer_neighbor_read_failure_is_not_treated_as_an_empty_library() {
        let mut ui = super::super::ui::Ui::default();
        let door = ReadFailureDoor;
        let mut build = Build::new(&mut ui, &door, 2);
        let result = photo_position(&mut build, "photo:current");
        assert_eq!(
            result,
            Err(super::super::door::Refused("read failed".to_owned()))
        );
    }

    fn part(reference: &str, hash: u8) -> wire::Releasable {
        wire::Releasable {
            os_ref: reference.to_owned(),
            content_hash: vec![hash; 32],
            size: 20,
            media_type: "image/jpeg".to_owned(),
        }
    }

    #[test]
    fn partial_live_photo_deletion_acknowledges_only_confirmed_part() {
        let items = vec![part("asset-1#still", 1), part("asset-1#motion", 2)];
        let confirmed = confirmed_deleted_items(&items, &["asset-1#still".to_owned()])
            .expect("one exact confirmed part is accepted");
        assert_eq!(confirmed.len(), 1);
        assert_eq!(confirmed[0].os_ref, "asset-1#still");
        assert_eq!(confirmed[0].content_hash, vec![1; 32]);
    }

    #[test]
    fn invalid_photo_deletion_receipt_is_rejected_before_acknowledgement() {
        let items = vec![part("asset-1#still", 1), part("asset-1#motion", 2)];
        assert!(
            confirmed_deleted_items(
                &items,
                &["asset-1#still".to_owned(), "asset-1#still".to_owned()]
            )
            .is_none()
        );
        assert!(confirmed_deleted_items(&items, &["asset-2#still".to_owned()]).is_none());
    }
}
