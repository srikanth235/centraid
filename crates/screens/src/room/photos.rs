mod camera;
mod edit;
mod editor;
pub(super) mod gallery;
mod info;
mod live;
pub(super) mod on_this_day;
mod send;
mod when;

use std::collections::{BTreeMap, BTreeSet};

use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, photos as reads};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks::{self, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{
    Locale, fill, home as home_words, photo_live as live_words, photos as words, shared,
};
use gallery::{Gallery, Scope};

pub const PHOTOS: &str = "photos";
pub const COLLECTIONS: &str = "photos/collections";
const UTILITIES: &str = "photos/utilities";
const SHELF_STARRED: &str = "photos/shelf/starred";
const SHELF_VIDEOS: &str = "photos/shelf/videos";
const SHELF_ARCHIVED: &str = "photos/shelf/archived";
pub const PLACES: &str = "photos/places";
const UNPLACED: &str = "photos/places/unplaced";
pub const NEW_ALBUM: &str = "photos/albums/new";
pub const NEW_PLACE: &str = "photos/places/new";
/// The same two forms, for the photos that will go in what they make.
const NEW_ALBUM_FOR: &str = "photos/albums/new/";
const NEW_PLACE_FOR: &str = "photos/places/new/";
pub const TRASH: &str = "photos/trash";
const DELETE_CHOICE: &str = "photos/delete/";
const ALBUMS_FOR: &str = "photos/albums-for/";
const FREE_SPACE: &str = "photos/free-space";
const ROLL_GONE: &str = "photos/roll-gone";
const FREE_SPACE_BATCH: u64 = 100;
const EMPTY_TRASH_COUNTED: usize = 2_000;

const EN: Locale = Locale::En;

const SLIDESHOW_INTERVAL_MS: u32 = 4_000;

const VIEW_PREF_KEY: &str = "view.photos";
const MAX_NAME_CHARS: usize = 200;
const PAGE: usize = 50;
const FILTER_STARRED: &str = "filter/starred";

#[must_use]
pub fn registry() -> Registry {
    let gallery = Gallery::default();
    Registry::new()
        .exact(PLACES, || Box::new(PlacesList::default()))
        .exact(NEW_ALBUM, || Box::new(NewAlbumForm::default()))
        .exact(NEW_PLACE, || Box::new(NewPlaceForm::default()))
        .exact(FREE_SPACE, || {
            Box::new(FreeSpaceReview {
                pending: None,
                albums_loaded: 50,
            })
        })
        .exact(ROLL_GONE, || Box::new(RollGoneReview))
        .exact(UTILITIES, || Box::new(Utilities))
        .with(Box::new(move |key| {
            let shelf = |scope| -> Option<Box<dyn RoomScreen>> {
                Some(Box::new(ShelfPage {
                    scope,
                    gallery: gallery.clone(),
                    loaded: PAGE,
                }))
            };
            match key {
                PHOTOS => {
                    return Some(Box::new(LibraryPage {
                        gallery: gallery.clone(),
                        loaded: PAGE,
                        window: None,
                        tally: None,
                        zoom: None,
                    }));
                }
                COLLECTIONS => {
                    return Some(Box::new(Collections {
                        gallery: gallery.clone(),
                        loaded: PAGE,
                    }));
                }
                SHELF_STARRED => return shelf(Scope::Starred),
                SHELF_VIDEOS => return shelf(Scope::Videos),
                SHELF_ARCHIVED => return shelf(Scope::Archived),
                UNPLACED => return shelf(Scope::Unplaced),
                _ => {}
            }
            if let Some(ids) = key.strip_prefix(DELETE_CHOICE) {
                return Some(Box::new(DeleteChoice {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    offered: Vec::new(),
                    pending: None,
                }));
            }
            if let Some(ids) = key.strip_prefix(ALBUMS_FOR) {
                return Some(Box::new(PickAlbumForPhoto {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    loaded: 50,
                }));
            }
            if let Some(ids) = key.strip_prefix(send::ROUTE) {
                return Some(Box::new(send::SendPage::of(ids)));
            }
            if let Some(ids) = key.strip_prefix(NEW_ALBUM_FOR) {
                return Some(Box::new(NewAlbumForm {
                    photos: ids.split(',').map(str::to_owned).collect(),
                    ..Default::default()
                }));
            }
            if let Some(id) = key.strip_prefix(NEW_PLACE_FOR) {
                return Some(Box::new(NewPlaceForm {
                    photo: Some(id.to_owned()),
                    ..Default::default()
                }));
            }
            if let Some(day) = key.strip_prefix(on_this_day::ROUTE) {
                return on_this_day::DayPage::of(day)
                    .map(|page| Box::new(page) as Box<dyn RoomScreen>);
            }
            if let Some(rest) = key.strip_prefix("photos/slideshow/") {
                let (id, scope) = Scope::split(rest)?;
                return Some(Box::new(SlideshowStage {
                    id: id.to_owned(),
                    scope,
                    gallery: gallery.clone(),
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/photo/") {
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(editor::PhotoEditor::new(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/when") {
                    return Some(Box::new(when::ChangeWhen::new(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/edited-copy") {
                    return Some(Box::new(EditedCopyPage {
                        source_id: id.to_owned(),
                    }));
                }
                if let Some(page) =
                    super::versions::resolve("photos/photo", rest, &words::title(EN))
                {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/albums") {
                    return Some(Box::new(PickAlbumForPhoto {
                        ids: vec![id.to_owned()],
                        loaded: 50,
                    }));
                }
                if let Some(id) = rest.strip_suffix("/place") {
                    return Some(Box::new(PickPlaceForPhoto {
                        photo_id: id.to_owned(),
                        present: Vec::new(),
                        loaded: PAGE,
                    }));
                }
                let (id, scope) = Scope::split(rest)?;
                return Some(Box::new(PhotoViewer {
                    gallery: gallery.clone(),
                    id: id.to_owned(),
                    scope,
                    details_open: false,
                    original_error: None,
                    live: live::Live::default(),
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/album/") {
                if let Some(id) = rest.strip_suffix("/add") {
                    return Some(Box::new(AddPhotosToAlbum {
                        album_id: id.to_owned(),
                        gallery: gallery.clone(),
                        loaded: PAGE,
                    }));
                }
                return Some(Box::new(AlbumDetail {
                    id: rest.to_owned(),
                    gallery: gallery.clone(),
                    loaded: PAGE,
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/place/") {
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(MergePlacePick { id: id.to_owned() }));
                }
                return Some(Box::new(PlaceDetail {
                    id: rest.to_owned(),
                    gallery: gallery.clone(),
                    loaded: PAGE,
                }));
            }
            None
        }))
}

fn committed_pop(done: super::door::Done) -> Outcome {
    if !done.supersedes_undo {
        return Outcome::pop();
    }
    let mut outcome = Outcome::done(&done.sentence, done.undo);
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
        return wire::RoomPhotoZoom::All;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return wire::RoomPhotoZoom::All;
    };
    match val.get("zoom").and_then(Value::as_str) {
        Some("years") => wire::RoomPhotoZoom::Years,
        Some("months") => wire::RoomPhotoZoom::Months,
        _ => wire::RoomPhotoZoom::All,
    }
}

fn save_zoom(door: &dyn Door, zoom: wire::RoomPhotoZoom) {
    let label = match zoom {
        wire::RoomPhotoZoom::Years => "years",
        wire::RoomPhotoZoom::Months => "months",
        _ => "all",
    };
    let payload = json!({ "v": 1, "zoom": label }).to_string();
    let _ = door.device_put(VIEW_PREF_KEY, &payload);
}

fn restore_state(
    door: &dyn Door,
    content_hashes: Vec<Vec<u8>>,
) -> Option<wire::RestoreStateResponse> {
    match door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::RestoreState(
                wire::RestoreStateRequest { content_hashes },
            )),
        })
        .ok()?
        .kind
    {
        Some(wire::response::Kind::RestoreState(answer)) => Some(answer),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Away {
    Coming,
    Absent,
}

fn away(door: &dyn Door, blob: &str) -> Option<Away> {
    let hash = centraid_vault::blob::decode_hash(blob)?;
    let answer = restore_state(door, vec![hash.to_vec()])?;
    if !answer.absent.is_empty() {
        return Some(Away::Absent);
    }
    crate::backup::line::restore_sentence(EN, &answer.progress?)?;
    (!answer.not_back.is_empty()).then_some(Away::Coming)
}

struct Restoring {
    sentence: String,
    coming: BTreeSet<String>,
}

fn restoring<'a>(
    door: &dyn Door,
    photos: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<Restoring> {
    let mut owners: BTreeMap<[u8; 32], Vec<&str>> = BTreeMap::new();
    for (id, blob) in photos {
        if let Some(hash) = centraid_vault::blob::decode_hash(blob) {
            owners.entry(hash).or_default().push(id);
        }
    }
    let answer = restore_state(door, owners.keys().map(|hash| hash.to_vec()).collect())?;
    let sentence = crate::backup::line::restore_sentence(EN, &answer.progress?)?;
    let coming = answer
        .not_back
        .iter()
        .filter_map(|hash| <[u8; 32]>::try_from(hash.as_slice()).ok())
        .filter_map(|hash| owners.get(&hash))
        .flatten()
        .map(|id| (*id).to_owned())
        .collect();
    Some(Restoring { sentence, coming })
}

fn mark_original_coming(sections: &mut [wire::RoomPhotoSection], coming: &BTreeSet<String>) {
    for tile in sections
        .iter_mut()
        .flat_map(|section| section.tiles.iter_mut())
    {
        let id = tile.thumb.as_ref().map_or("", |thumb| thumb.r#ref.as_str());
        if coming.contains(id) {
            tile.original_coming = true;
            tile.a11y_label = format!("{}. {}", tile.a11y_label, words::original_coming_tile(EN));
        }
    }
}

fn unconfirmed_hashes(door: &dyn Door, blobs: impl Iterator<Item = [u8; 32]>) -> Vec<Vec<u8>> {
    let hashes: Vec<_> = blobs
        .map(|hash| hash.to_vec())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if hashes.is_empty() {
        return Vec::new();
    }
    match door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
                content_hash: Vec::new(),
                content_hashes: hashes.clone(),
            })),
        })
        .map(|response| response.kind)
    {
        Ok(Some(wire::response::Kind::HeldWhole(answer))) => answer.not_held,
        _ => hashes,
    }
}

struct Originals {
    is_video: bool,
    still: String,
    motion: Option<String>,
}

impl From<reads::TrashedPhoto> for Originals {
    fn from(photo: reads::TrashedPhoto) -> Self {
        Self {
            is_video: photo.is_video,
            still: photo.blob,
            motion: photo.motion_blob,
        }
    }
}

impl Originals {
    fn files(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.still).chain(self.motion.iter())
    }
}

fn unbacked_photos(door: &dyn Door, photos: &[Originals]) -> usize {
    let missing: BTreeSet<_> = unconfirmed_hashes(
        door,
        photos
            .iter()
            .flat_map(Originals::files)
            .filter_map(|hash| centraid_vault::blob::decode_hash(hash)),
    )
    .into_iter()
    .collect();
    photos
        .iter()
        .filter(|photo| {
            photo.files().any(|hash| {
                centraid_vault::blob::decode_hash(hash)
                    .is_none_or(|hash| missing.contains(hash.as_slice()))
            })
        })
        .count()
}

fn unbacked_warning(door: &dyn Door, photos: &[Originals]) -> String {
    match unbacked_photos(door, photos) {
        0 => String::new(),
        1 if photos.len() == 1 && photos[0].is_video => words::unbacked_up_warning_video(EN),
        1 if photos.len() == 1 => words::unbacked_up_warning_one(EN),
        n => words::unbacked_up_warning_many(EN, n as u64),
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

/// Each distinct library ref occupies space on the phone, even when two refs share a backup hash.
/// The core acknowledges one exact (hash, ref) pair for each confirmed deletion.
fn release_totals<'a>(items: impl IntoIterator<Item = &'a wire::Releasable>) -> Option<(u32, i64)> {
    let mut refs = BTreeSet::new();
    let mut bytes = 0_i64;
    for item in items {
        if item.content_hash.len() != 32 || item.os_ref.is_empty() || !refs.insert(&item.os_ref) {
            return None;
        }
        bytes = bytes.checked_add(i64::try_from(item.size).ok()?)?;
    }
    Some((u32::try_from(refs.len()).ok()?, bytes))
}

fn acknowledge_released(door: &dyn Door, items: &[&wire::Releasable]) -> Result<u32, String> {
    let locators = items
        .iter()
        .map(|item| wire::ReleasedLocator {
            content_hash: item.content_hash.clone(),
            os_ref: item.os_ref.clone(),
        })
        .collect();
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Released(wire::ReleasedRequest {
                locators,
            })),
        })
        .map_err(|_| words::free_up_space_failed(EN))?;
    match response.kind {
        Some(wire::response::Kind::Released(answer)) => Ok(answer.recorded),
        _ => Err(words::free_up_space_failed(EN)),
    }
}

/// The library items that hold these photographs' originals on this phone: what "Delete from
/// Centraid and this phone" would ask the phone to delete. Empty when the phone holds none, or when
/// the door cannot say.
fn library_items_of(door: &dyn Door, photos: &[Originals]) -> Vec<wire::Releasable> {
    let hashes: BTreeSet<_> = photos
        .iter()
        .flat_map(Originals::files)
        .filter_map(|blob| centraid_vault::blob::decode_hash(blob))
        .map(|hash| hash.to_vec())
        .collect();
    let hashes: Vec<_> = hashes.into_iter().collect();
    let mut items = Vec::new();
    for page in hashes.chunks(centraid_core::phone::MAX_LIBRARY_REFS) {
        match door
            .call(&wire::Request {
                kind: Some(wire::request::Kind::LibraryRefs(wire::LibraryRefsRequest {
                    content_hashes: page.to_vec(),
                })),
            })
            .map(|response| response.kind)
        {
            Ok(Some(wire::response::Kind::LibraryRefs(answer))) => items.extend(answer.items),
            _ => return Vec::new(),
        }
    }
    items
}

fn originals_of(door: &dyn Door, ids: &[String]) -> Result<Vec<Originals>, String> {
    let reader = door.reader().map_err(|_| shared::read_failed(EN))?;
    let mut originals = Vec::new();
    for id in ids {
        let photo = reader
            .run(&reads::BY_ID, &Args::new().text("id", id))
            .map_err(|_| shared::read_failed(EN))?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| shared::read_failed(EN))?;
        originals.push(Originals {
            is_video: photo.form == "video",
            still: photo.blob,
            motion: photo.motion_blob,
        });
    }
    Ok(originals)
}

/// What Delete does to these photographs: the plain trash when the phone's camera roll holds none of
/// them (or cannot delete), else the one question, asked once.
fn delete_entry(e: &mut Event<'_>, ids: &[String], replace: bool) -> Outcome {
    if e.door.photo_delete_supported()
        && let Ok(photos) = originals_of(e.door, ids)
        && !library_items_of(e.door, &photos).is_empty()
    {
        let key = format!("{DELETE_CHOICE}{}", ids.join(","));
        return if replace {
            Outcome::swap(&key)
        } else {
            Outcome::push(&key)
        };
    }
    match e.door.act(&Act::new("entity.trash", json!({ "ids": ids }))) {
        Ok(done) => Outcome::done(&done.sentence, done.undo),
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// The live photographs the phone's camera roll no longer holds: id, title, blob.
fn roll_gone_rows(b: &mut Build<'_>) -> Vec<centraid_domain::apps::photos::RollGone> {
    b.pages(&reads::ROLL_GONE, &Args::new(), 100, LastPage::Keep)
        .map(|answer| answer.rows)
        .unwrap_or_default()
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

fn long_day(door: &dyn Door, wall: &str) -> String {
    civil::long(EN, wall.get(..10).unwrap_or(wall), &door.today())
}

/// The file format a member knows (`JPEG`, `HEIC`, `MOV`), never the media type.
fn format_name(media_type: &str) -> String {
    let sub = media_type.rsplit('/').next().unwrap_or(media_type);
    match sub {
        "quicktime" => "MOV".to_owned(),
        "x-adobe-dng" => "DNG".to_owned(),
        "x-canon-cr2" => "CR2".to_owned(),
        "x-canon-cr3" => "CR3".to_owned(),
        "x-nikon-nef" => "NEF".to_owned(),
        "x-sony-arw" => "ARW".to_owned(),
        "x-fuji-raf" => "RAF".to_owned(),
        "x-olympus-orf" => "ORF".to_owned(),
        "x-panasonic-rw2" => "RW2".to_owned(),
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

fn tile_of(
    door: &dyn Door,
    sel: &mut Sel,
    id: &str,
    photo: &reads::PhotoTile,
    tap: Handler,
) -> wire::RoomPhotoTile {
    let label = if photo.title.is_empty() {
        let taken = photo.taken_at.as_deref().unwrap_or(&photo.at);
        long_day(door, &taken_wall(door, taken, photo.offset_min))
    } else {
        photo.title.clone()
    };
    wire::RoomPhotoTile {
        selector_id: sel.on(id.to_owned(), tap),
        kind: tile_kind(&photo.form) as i32,
        thumb: Some(wire::RoomThumb {
            r#ref: photo.id.clone(),
            alt: label.clone(),
            ..Default::default()
        }),
        duration_label: format_duration(photo.duration_s),
        starred: photo.starred,
        badge: if photo.live {
            live_words::live(EN)
        } else {
            String::new()
        },
        a11y_label: if photo.live {
            format!("{label}. {}", live_words::live_photo(EN))
        } else {
            label
        },
        ..Default::default()
    }
}

/// The photos of a chat's answer, each opening in its album when they are all from one.
pub(super) fn answer_tiles(
    b: &mut Build<'_>,
    key: &str,
    photos: &[reads::PhotoTile],
    album: Option<&str>,
) -> Vec<wire::RoomPhotoTile> {
    let scope = album.map_or(Scope::Library, |id| Scope::Album(id.to_owned()));
    photos
        .iter()
        .map(|photo| {
            tile_of(
                b.door,
                &mut b.sel,
                &format!("{key}/{}", photo.id),
                photo,
                Handler::Open(scope.photo(&photo.id)),
            )
        })
        .collect()
}

/// The tiles of photos already in the Library's order, under the headings of the zoom. A run keeps
/// the order it is given: a photo taken far away can have an earlier day on the wall than the one
/// before it.
fn build_photo_sections(
    door: &dyn Door,
    sel: &mut Sel,
    rows: &[reads::PhotoTile],
    zoom: wire::RoomPhotoZoom,
    scope: &Scope,
    selecting: bool,
    is_picked: impl Fn(&str) -> bool,
) -> Vec<wire::RoomPhotoSection> {
    let headed = matches!(
        zoom,
        wire::RoomPhotoZoom::Years | wire::RoomPhotoZoom::Months
    );
    let mut sections: Vec<(String, Vec<wire::RoomPhotoTile>)> = Vec::new();
    for photo in rows {
        let stamp = taken_wall(
            door,
            photo.taken_at.as_deref().unwrap_or(&photo.at),
            photo.offset_min,
        );
        let key = match zoom {
            wire::RoomPhotoZoom::Years => stamp.get(..4),
            _ => stamp.get(..7),
        }
        .unwrap_or(&stamp);
        let handler = if selecting {
            Handler::Pick(photo.id.clone())
        } else if *scope == Scope::Found {
            Handler::OpenSearchResult(scope.photo(&photo.id))
        } else {
            Handler::Open(scope.photo(&photo.id))
        };
        let tile = wire::RoomPhotoTile {
            selected: is_picked(&photo.id),
            ..tile_of(door, sel, &format!("tile/{}", photo.id), photo, handler)
        };
        let at = if headed {
            sections.iter().position(|(at, _)| at == key)
        } else {
            sections
                .len()
                .checked_sub(1)
                .filter(|last| sections[*last].0 == key)
        };
        match at {
            Some(at) => sections[at].1.push(tile),
            None => sections.push((key.to_owned(), vec![tile])),
        }
    }
    if headed {
        sections.sort_by(|(a, _), (b, _)| a.cmp(b));
    }
    sections
        .into_iter()
        .map(|(key, tiles)| {
            let date = if zoom == wire::RoomPhotoZoom::Years {
                key
            } else {
                civil::month_year(EN, &key)
            };
            wire::RoomPhotoSection {
                heading: if headed { date.clone() } else { String::new() },
                date,
                tiles,
                note: false,
            }
        })
        .collect()
}

fn grid_selection(sel: &mut Sel, selecting: bool) -> String {
    sel.on("photo-grid-run", Handler::SelectPhotos { start: false });
    if selecting {
        String::new()
    } else {
        sel.on("photo-grid-select", Handler::SelectPhotos { start: true })
    }
}

/// A page of one list, drawn as the page's own grid.
fn grid_of(
    b: &mut Build<'_>,
    tiles: &[reads::PhotoTile],
    scope: &Scope,
    selectable: bool,
    next_page_selector_id: String,
) -> wire::RoomBlock {
    let selecting = selectable && b.ui.selecting();
    let sections = build_photo_sections(
        b.door,
        &mut b.sel,
        tiles,
        wire::RoomPhotoZoom::All,
        scope,
        selecting,
        |id| b.ui.is_picked(id),
    );
    blocks::photo_grid(wire::RoomPhotoGrid {
        sections,
        next_page_selector_id,
        selecting,
        select_selector_id: if selectable {
            grid_selection(&mut b.sel, selecting)
        } else {
            String::new()
        },
        ..Default::default()
    })
}

/// How many photos a list holds, and the grid of its first ones.
#[derive(Default)]
pub(super) struct Listed {
    pub(super) count: String,
    pub(super) content: Vec<wire::RoomBlock>,
}

fn gallery_picks(b: &Build<'_>, tiles: &[reads::PhotoTile], others: &[String]) -> Vec<String> {
    let count = b.ui.picked_count();
    if count == 0 || others.is_empty() {
        return Vec::new();
    }
    let shown = tiles.iter().filter(|tile| b.ui.is_picked(&tile.id)).count();
    others
        .iter()
        .filter(|id| b.ui.is_picked(id))
        .take(count.saturating_sub(shown))
        .cloned()
        .collect()
}

fn library_picks(
    b: &mut Build<'_>,
    tiles: &[reads::PhotoTile],
) -> Result<Vec<String>, super::door::Refused> {
    let mut listed_elsewhere = Vec::new();
    if b.ui.selecting() && b.ui.picked_count() != 0 {
        let visible = tiles.iter().map(|t| t.id.as_str()).collect::<BTreeSet<_>>();
        let other =
            b.ui.picked()
                .filter(|id| !visible.contains(id))
                .map(str::to_owned)
                .collect::<Vec<_>>();
        for ids in other.chunks(reads::TILES_AT_ONCE) {
            listed_elsewhere.extend(b.run(&reads::LIBRARY_MEMBERS, &reads::tiles_of(ids))?.rows);
        }
    }
    Ok(listed_elsewhere)
}

/// The first `loaded` photos of a list, and how many it holds.
fn listed(
    b: &mut Build<'_>,
    gallery: &Gallery,
    scope: &Scope,
    loaded: usize,
) -> Result<Listed, super::door::Refused> {
    let photos = gallery.list(b, scope)?;
    let shown = &photos.ids[..photos.ids.len().min(loaded)];
    let tiles = gallery::tiles(b, shown)?;
    let retained = gallery_picks(b, &tiles, &photos.ids[shown.len()..]);
    b.ui.list_window(tiles.iter().map(|tile| tile.id.clone()), retained);
    let next = if shown.len() < photos.ids.len() {
        b.sel.next_page("grid/more", "grid")
    } else {
        String::new()
    };
    Ok(Listed {
        count: gallery::counted(photos.ids.len(), photos.videos),
        content: if tiles.is_empty() {
            Vec::new()
        } else {
            vec![grid_of(b, &tiles, scope, true, next)]
        },
    })
}

/// A list of photos on a page of another app: its first `loaded`, and whether it goes on.
pub(super) fn photos_in(
    b: &mut Build<'_>,
    scope: &Scope,
    loaded: usize,
    next_page: (&str, &str),
) -> Result<Listed, super::door::Refused> {
    let photos = Gallery::default().list(b, scope)?;
    let shown = &photos.ids[..photos.ids.len().min(loaded)];
    let tiles = gallery::tiles(b, shown)?;
    let next = if shown.len() < photos.ids.len() {
        b.sel.next_page(next_page.0, next_page.1)
    } else {
        String::new()
    };
    Ok(Listed {
        count: gallery::counted(photos.ids.len(), photos.videos),
        content: vec![grid_of(b, &tiles, scope, false, next)],
    })
}

/// A grid of photos known by id and name alone.
pub(super) fn plain_grid(
    b: &mut Build<'_>,
    photos: &[(String, String)],
    next_page_selector_id: String,
) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        sections: vec![wire::RoomPhotoSection {
            tiles: plain_tiles(b, photos, |id| Handler::Open(Scope::Library.photo(id))),
            ..Default::default()
        }],
        next_page_selector_id,
        ..Default::default()
    })
}

/// Photos to choose one of. The whole library opens at its foot, where the newest are.
pub(super) fn choices(
    b: &mut Build<'_>,
    photos: &[(String, String)],
    next_page_selector_id: String,
    library: bool,
    tap: impl Fn(&str) -> Handler,
) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        sections: vec![wire::RoomPhotoSection {
            tiles: plain_tiles(b, photos, tap),
            ..Default::default()
        }],
        next_page_selector_id,
        library,
        ..Default::default()
    })
}

/// One line of a few photos inside a page of other things.
pub(super) fn strip(
    b: &mut Build<'_>,
    photos: &[(String, String)],
    scope: &Scope,
) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        zoom: wire::RoomPhotoZoom::Months as i32,
        sections: vec![wire::RoomPhotoSection {
            tiles: plain_tiles(b, photos, |id| Handler::Open(scope.photo(id))),
            ..Default::default()
        }],
        in_page: true,
        ..Default::default()
    })
}

fn plain_tiles(
    b: &mut Build<'_>,
    photos: &[(String, String)],
    tap: impl Fn(&str) -> Handler,
) -> Vec<wire::RoomPhotoTile> {
    photos
        .iter()
        .map(|(id, title)| wire::RoomPhotoTile {
            selector_id: b.sel.on(format!("tile/{id}"), tap(id)),
            kind: wire::RoomPhotoTileKind::Photo as i32,
            thumb: Some(wire::RoomThumb {
                r#ref: id.clone(),
                alt: title.clone(),
                ..Default::default()
            }),
            a11y_label: title.clone(),
            ..Default::default()
        })
        .collect()
}

const SEARCHED: &[&str] = &["photo", "album", "place"];

/// The photos found, as one grid in the order found, and under it the albums and places found.
fn search_content(
    b: &mut Build<'_>,
    gallery: &Gallery,
    only_starred: bool,
    selectable: bool,
) -> Result<Vec<wire::RoomBlock>, super::door::Refused> {
    let selecting = selectable && b.ui.selecting();
    let hits: Vec<_> = b.ui.search_hits().to_vec();
    let (photos, others): (Vec<_>, Vec<_>) = hits
        .into_iter()
        .partition(|hit| hit.entity == "photo" && !hit.in_earlier_version);
    let ids: Vec<String> = photos.into_iter().map(|hit| hit.id).collect();
    let mut tiles = gallery::tiles(b, &ids)?;
    tiles.retain(|tile| !only_starred || tile.starred);
    let picked =
        b.ui.buffered_picks()
            .filter(|hit| hit.entity == "photo" && !hit.in_earlier_version)
            .map(|hit| hit.id.clone())
            .collect::<Vec<_>>();
    let retained = gallery::tiles(b, &picked)?
        .into_iter()
        .filter(|tile| !only_starred || tile.starred)
        .map(|tile| tile.id)
        .collect();
    b.ui.list_window(tiles.iter().map(|tile| tile.id.clone()), retained);
    gallery.found(tiles.iter().map(|tile| tile.id.clone()).collect());

    let mut content = Vec::new();
    if !tiles.is_empty() {
        let mut grid = grid_of(b, &tiles, &Scope::Found, selectable, String::new());
        if let Some(wire::room_block::Kind::PhotoGrid(grid)) = grid.kind.as_mut() {
            grid.in_page = true;
        }
        content.push(grid);
    }
    let today = b.ui.search_today.clone();
    let rows: Vec<_> = others
        .iter()
        .filter(|_| !only_starred && !selecting)
        .map(|hit| {
            let route = if hit.in_earlier_version {
                super::home::route_for_versions(&hit.entity, &hit.id)
            } else {
                super::home::route_for_entity(&hit.entity, &hit.id)
            };
            let mut row = search_view::plain_row(
                &mut b.sel,
                hit,
                &format!("search/hit/{}", hit.id),
                Handler::OpenSearchResult(route),
                &today,
            );
            if hit.in_earlier_version {
                row.meta = shared::search_in_earlier_version(EN);
            }
            blocks::block(wire::room_block::Kind::Row(Box::new(row)))
        })
        .collect();
    let more = b.ui.has_more_search_hits();
    if more || !rows.is_empty() {
        let mut section = blocks::section(&mut b.sel, "search/section/rows", "").blocks(rows);
        if more {
            section = section.next_page(&mut b.sel, "search/more");
        }
        content.push(section.into_block());
    }
    Ok(content)
}

fn photos_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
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
    frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    )
}

struct Utilities;

impl RoomScreen for Utilities {
    fn key(&self) -> String {
        UTILITIES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        room(wire::RoomKind::PushedPage, UTILITIES)
            .title(&words::section_utilities(EN))
            .back_from(b, &words::title(EN))
            .ready(vec![utilities(b, "")])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        handle_nav(e, tag).unwrap_or_default()
    }
}

fn utilities(b: &mut Build<'_>, title: &str) -> wire::RoomBlock {
    let following = super::follow::items(b, "camera_roll");
    let roll_gone = roll_gone_rows(b).len();
    let free_space = b.door.photo_delete_supported();
    let sel = &mut b.sel;
    let follow_row = |item: wire::RoomMenuItem| {
        let key = super::more::follow_icon(&item);
        blocks::block(wire::room_block::Kind::Row(Box::new(wire::RoomRow {
            selector_id: item.selector_id,
            title: item.label,
            meta: item.secondary,
            mark: Some(blocks::glyph_mark(key, "photos")),
            chevron: item.enabled,
            informational: !item.enabled,
            ..wire::RoomRow::default()
        })))
    };
    let mut rows: Vec<wire::RoomBlock> = following.into_iter().map(follow_row).collect();
    if roll_gone > 0 {
        rows.push(
            blocks::row(
                sel,
                "collections/roll-gone",
                &words::roll_gone_entry(EN),
                Handler::Open(ROLL_GONE.to_owned()),
            )
            .meta(&roll_gone.to_string())
            .mark(blocks::glyph_mark("Smartphone", "photos"))
            .chevron()
            .into_block(),
        );
    }
    if free_space {
        rows.push(
            blocks::row(
                sel,
                "collections/free-space",
                &words::free_up_space_title(EN),
                Handler::Open(FREE_SPACE.to_owned()),
            )
            .mark(blocks::glyph_mark("Archive", "photos"))
            .chevron()
            .into_block(),
        );
    }
    rows.push(
        blocks::row(
            sel,
            "collections/export",
            &words::more_export(EN),
            Handler::Tag("collections:export".to_owned()),
        )
        .meta(&words::more_export_meta(EN))
        .mark(blocks::glyph_mark("Upload", "photos"))
        .chevron()
        .into_block(),
    );
    rows.push(
        blocks::row(
            sel,
            "collections/trash",
            &shared::trash_entry(EN),
            Handler::Open(TRASH.to_owned()),
        )
        .meta(&shared::trash_entry_meta(EN))
        .mark(blocks::glyph_mark("Trash", "photos"))
        .chevron()
        .into_block(),
    );
    blocks::section(sel, "section/utilities", title)
        .style(wire::RoomSectionStyle::Title)
        .blocks(rows)
        .into_block()
}

fn handle_nav(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/library" => Some(Outcome::replace(PHOTOS)),
        "tab:tab/collections" => Some(Outcome::replace(COLLECTIONS)),
        "collections:export" => Some(super::export::ask(
            "photo.export_zip",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

fn selected_photos(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<reads::SelectedPhoto>, String> {
    if ids.len() > centraid_domain::action::MAX_TARGETS {
        return Err(shared::selection_limit(EN));
    }
    let mut photos = Vec::with_capacity(ids.len());
    for page in ids.chunks(reads::TILES_AT_ONCE) {
        let answer = b
            .run(&reads::SELECTION, &reads::tiles_of(page))
            .map_err(|error| error.0)?;
        photos.extend(answer.rows);
    }
    if photos.len() != ids.len() {
        return Err(words::not_found(EN));
    }
    Ok(photos)
}

/// A sheet edits the exact set it opened on, never a subset of the surviving photos.
pub(super) fn edit_targets(
    b: &mut Build<'_>,
    route: &str,
) -> Result<Vec<reads::SelectedPhoto>, String> {
    let ids: Vec<_> = route
        .split(',')
        .take(centraid_domain::action::MAX_TARGETS + 1)
        .map(str::to_owned)
        .collect();
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err(words::not_found(EN));
    }
    selected_photos(b, &ids)
}

fn selection_actions(
    b: &mut Build<'_>,
    ids: &[String],
    archived_shelf: bool,
) -> Vec<wire::RoomMenuItem> {
    if !b.ui.selecting() {
        return Vec::new();
    }
    let photos = selected_photos(b, ids).unwrap_or_default();
    let starred = !photos.is_empty() && photos.iter().all(|photo| photo.starred);
    let (key, label, command) = if starred {
        (
            "selection/unstar",
            words::menu_unstar(EN),
            "flag.clear/starred",
        )
    } else {
        ("selection/star", words::menu_star(EN), "flag.set/starred")
    };
    let targets: Vec<_> = photos
        .iter()
        .filter(|photo| photo.starred == starred)
        .map(|photo| &photo.id)
        .collect();
    let sel = &mut b.sel;
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        Handler::Tag("selection/trash".to_owned()),
    );
    trash.destructive = true;
    let mut actions = vec![
        blocks::menu_item(
            sel,
            "selection/album",
            &words::menu_add_to_album(EN),
            super::selecting::page(ids, |ids| format!("{ALBUMS_FOR}{}", ids.join(","))),
        ),
        blocks::menu_item(
            sel,
            key,
            &label,
            super::selecting::act(
                if targets.is_empty() { &[] } else { ids },
                Act::new(command, json!({ "flag": "starred", "ids": targets })),
            ),
        ),
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            super::selecting::page(ids, super::organize::route),
        ),
        blocks::menu_item(
            sel,
            "selection/when",
            &words::when_title(EN),
            super::selecting::page(ids, |ids| format!("photos/photo/{}/when", ids.join(","))),
        ),
        blocks::menu_item(
            sel,
            "selection/place",
            &words::menu_set_place(EN),
            super::selecting::page(ids, |ids| format!("photos/photo/{}/place", ids.join(","))),
        ),
        blocks::menu_item(
            sel,
            "selection/people",
            &words::edit_people(EN),
            super::selecting::page(ids, |ids| {
                super::person_links::picker_route(super::person_links::Tie::Depicts, &ids.join(","))
            }),
        ),
        trash,
    ];
    for (archived, key, label, command) in [
        (
            false,
            "selection/archive",
            words::verb_archive(EN),
            "flag.set/archived",
        ),
        (
            true,
            "selection/unarchive",
            words::verb_unarchive(EN),
            "flag.clear/archived",
        ),
    ] {
        let targets: Vec<_> = photos
            .iter()
            .filter(|photo| photo.archived == archived)
            .map(|photo| &photo.id)
            .collect();
        if !targets.is_empty() || (archived == archived_shelf && ids.is_empty()) {
            actions.push(blocks::menu_item(
                sel,
                key,
                &label,
                super::selecting::act(
                    ids,
                    Act::new(command, json!({ "flag": "archived", "ids": targets })),
                ),
            ));
        }
    }
    actions
}

fn grid_action(e: &mut Event<'_>, tag: &str, loaded: &mut usize) -> Outcome {
    match tag {
        "selection/trash" if e.ui.picked_count() > 0 => {
            let ids: Vec<_> = e.ui.picked().map(str::to_owned).collect();
            let outcome = delete_entry(e, &ids, false);
            if outcome.status.as_ref().is_none_or(|status| !status.refused) {
                e.ui.select_mode(false);
            }
            return outcome;
        }
        "next:grid" => *loaded = loaded.saturating_add(PAGE),
        _ => {}
    }
    Outcome::default()
}

fn add_menu(sel: &mut Sel, camera: bool) -> wire::RoomMenu {
    let mut item = |kind: &str, label: String, icon: &str| wire::RoomMenuItem {
        icon: icon.to_owned(),
        ..blocks::menu_item(
            sel,
            &format!("add/{kind}"),
            &label,
            Handler::Tag(format!("attach:{kind}")),
        )
    };
    let mut items = Vec::new();
    if camera {
        items.push(item("camera", words::add_take(EN), "Camera"));
    }
    items.push(item("picture", words::add_choose_file(EN), "FileText"));
    blocks::menu("photos-add", vec![blocks::menu_section("", items)], sel)
}

fn window_start(target: u32, total: usize) -> usize {
    let width = reads::LIBRARY_WINDOW.decl.bound;
    let last = total.saturating_sub(width).div_ceil(4) * 4;
    ((target as usize).saturating_sub(width / 2) / 4 * 4).min(last)
}

struct LibraryPage {
    gallery: Gallery,
    loaded: usize,
    window: Option<u32>,
    tally: Option<(reads::Stamp, reads::Tally)>,
    zoom: Option<wire::RoomPhotoZoom>,
}

/// The newest photos of the Library, or of its starred ones, and how many there are in all.
#[derive(Default)]
struct Newest {
    newer_count: Option<u32>,
    listed_elsewhere: Vec<String>,
    tiles: Vec<reads::PhotoTile>,
    more: bool,
    total: usize,
    videos: usize,
}

impl LibraryPage {
    fn library_tally(&mut self, b: &mut Build<'_>) -> Result<reads::Tally, super::door::Refused> {
        b.read(&reads::LIBRARY_COUNT.decl);
        let stamp = b.run(&reads::STAMP, &Args::new())?.rows.pop();
        if let Some((prior, tally)) = &self.tally
            && stamp.as_ref() == Some(prior)
        {
            return Ok(*tally);
        }
        let tally = b
            .run(&reads::LIBRARY_COUNT, &Args::new())?
            .rows
            .pop()
            .unwrap_or(reads::Tally {
                count: 0,
                videos: 0,
            });
        self.tally = stamp.map(|stamp| (stamp, tally));
        Ok(tally)
    }

    fn window_at(
        &mut self,
        b: &mut Build<'_>,
        target: u32,
    ) -> Result<Newest, super::door::Refused> {
        let tally = self.library_tally(b)?;
        let total = usize::try_from(tally.count).unwrap_or(0);
        let start = window_start(target, total);
        let mut tiles = b
            .run(
                &reads::LIBRARY_WINDOW,
                &reads::window_args(start, self.tally.as_ref()),
            )?
            .rows;
        tiles.reverse();
        let listed_elsewhere = library_picks(b, &tiles)?;
        Ok(Newest {
            newer_count: Some(u32::try_from(start).unwrap_or(0)),
            listed_elsewhere,
            more: start + tiles.len() < total,
            total,
            videos: usize::try_from(tally.videos).unwrap_or(0),
            tiles,
        })
    }

    fn newest(
        &mut self,
        b: &mut Build<'_>,
        only_starred: bool,
    ) -> Result<Newest, super::door::Refused> {
        if only_starred {
            let starred = self.gallery.list(b, &Scope::Starred)?;
            let from = starred.ids.len().saturating_sub(self.loaded);
            let tiles = gallery::tiles(b, &starred.ids[from..])?;
            return Ok(Newest {
                newer_count: None,
                listed_elsewhere: gallery_picks(b, &tiles, &starred.ids[..from]),
                tiles,
                more: from > 0,
                total: starred.ids.len(),
                videos: starred.videos,
            });
        }
        if let Some(target) = self.window {
            return self.window_at(b, target);
        }
        let page = b.pages(
            &reads::LIBRARY_GRID,
            &Args::new(),
            self.loaded,
            LastPage::Keep,
        )?;
        let mut tiles = page.rows;
        tiles.reverse();
        let more = page.next.is_some();
        let (total, videos) = if more {
            let tally = self.library_tally(b)?;
            (
                usize::try_from(tally.count).unwrap_or(0),
                usize::try_from(tally.videos).unwrap_or(0),
            )
        } else {
            let videos = tiles.iter().filter(|tile| tile.form == "video").count();
            (tiles.len(), videos)
        };
        Ok(Newest {
            newer_count: None,
            listed_elsewhere: if more {
                library_picks(b, &tiles)?
            } else {
                Vec::new()
            },
            tiles,
            more,
            total,
            videos,
        })
    }
}

impl RoomScreen for LibraryPage {
    fn key(&self) -> String {
        PHOTOS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let zoom = *self.zoom.get_or_insert_with(|| load_zoom(b.door));
        let only_starred = b.ui.is_filtered(FILTER_STARRED);
        let term = b.ui.search_term().trim().to_owned();

        let newest = if term.is_empty() {
            match self.newest(b, only_starred) {
                Ok(newest) => newest,
                Err(err) => {
                    return room(wire::RoomKind::AppPlace, PHOTOS)
                        .title(&words::title(EN))
                        .band(photos_band(b, PHOTOS))
                        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                        .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            Newest::default()
        };

        let rows = &newest.tiles;
        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, SEARCHED, &term)
        {
            return room(wire::RoomKind::AppPlace, PHOTOS)
                .title(&words::title(EN))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .band(photos_band(b, PHOTOS))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }

        if term.is_empty() {
            b.ui.list_window(rows.iter().map(|r| r.id.clone()), newest.listed_elsewhere);
        }

        let selecting = b.ui.selecting();
        let connection = if rows.is_empty() && term.is_empty() && !only_starred {
            super::follow::status(b.door, first::system("photos"))
        } else {
            None
        };
        let (coming, pending) = if !selecting && term.is_empty() && !only_starred {
            super::shell::photos_coming(b)
        } else {
            (None, false)
        };
        let mut importing = false;

        let mut f_all = blocks::iconed_item(
            blocks::menu_item(
                &mut b.sel,
                "filter/all",
                &words::filter_all_photos(EN),
                Handler::FilterClear,
            ),
            "Image",
        );
        f_all.checked = !only_starred;
        let mut f_starred = blocks::iconed_item(
            blocks::menu_item(
                &mut b.sel,
                FILTER_STARRED,
                &words::filter_starred(EN),
                Handler::Filter(FILTER_STARRED.to_owned()),
            ),
            "Star",
        );
        f_starred.checked = only_starred;

        let filter_menu = blocks::menu(
            "photos-filter-menu",
            vec![blocks::menu_section(
                &words::filter_section_show(EN),
                vec![f_all, f_starred],
            )],
            &mut b.sel,
        );

        let mut content = Vec::new();
        let mut restore_line = None;
        if !term.is_empty() {
            content = match search_content(b, &self.gallery, only_starred, true) {
                Ok(content) => content,
                Err(refused) => {
                    return room(wire::RoomKind::AppPlace, PHOTOS)
                        .title(&words::title(EN))
                        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                        .band(photos_band(b, PHOTOS))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            if content.is_empty() {
                content.push(blocks::no_match("photos", &term));
            }
        } else if rows.is_empty() {
            if only_starred {
                let mut clear_filters = blocks::action(
                    &mut b.sel,
                    "filters/clear",
                    &shared::kit_clear_filters(EN),
                    "SortFilter",
                    Handler::FilterClear,
                );
                clear_filters.quiet = true;
                content.push(blocks::empty(
                    glyph("Image", "photos"),
                    &words::empty_filtered_photos(EN),
                    Some(clear_filters),
                ));
            } else if let Some(status) = connection
                .filter(|s| (s.asking || s.enrolled) && super::follow::blocked(s).is_none())
            {
                importing = pending || status.asking || status.more;
                if !importing {
                    content.push(first::connected_empty(
                        b,
                        "photos",
                        glyph("Image", "photos"),
                        &words::empty_library_title(EN),
                    ));
                }
            } else {
                content.push(first::first_open_local(
                    b,
                    first::FirstOpen {
                        app: "photos",
                        icon: "Image",
                        hue: "photos",
                        sentence: home_words::first_open_photos(EN),
                        action: (
                            first::import("photos"),
                            home_words::first_open_import_photos(EN),
                            "Download",
                        ),
                        also: Some((
                            Handler::Tag("attach:picture".to_owned()),
                            words::choose_photo_or_video(EN),
                        )),
                    },
                ));
            }
        } else {
            let grouped_by = if selecting {
                wire::RoomPhotoZoom::All
            } else {
                zoom
            };
            let scope = if only_starred {
                Scope::Starred
            } else {
                Scope::Library
            };
            let mut sections = build_photo_sections(
                b.door,
                &mut b.sel,
                rows,
                grouped_by,
                &scope,
                selecting,
                |id| b.ui.is_picked(id),
            );
            if let Some(restoring) = restoring(
                b.door,
                rows.iter().map(|row| (row.id.as_str(), row.blob.as_str())),
            ) {
                mark_original_coming(&mut sections, &restoring.coming);
                restore_line = Some(restoring.sentence);
            }
            let next_page = if newest.more {
                b.sel.next_page("grid/more", "grid")
            } else {
                String::new()
            };
            blocks::canvas(&mut b.sel, "photo-grid-zoom", "zoom");
            blocks::canvas(&mut b.sel, "photo-grid-scrub", "scrub");
            // Picking is done at full size, and the Years/Months/All pill would sit over the
            // selection bar: a grid without a zoom draws as All and carries no pill.
            let shown_zoom = if selecting {
                wire::RoomPhotoZoom::Unspecified
            } else {
                zoom
            };
            let scrubber = if (!selecting || newest.newer_count.is_some())
                && !only_starred
                && newest.total > 1
            {
                Some(wire::RoomPhotoScrubber {
                    total: u32::try_from(newest.total).unwrap_or(u32::MAX),
                    a11y_label: words::scrub_a11y(EN),
                })
            } else {
                None
            };
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: shown_zoom as i32,
                select_selector_id: grid_selection(&mut b.sel, selecting),
                sections,
                next_page_selector_id: next_page,
                viewer: None,
                scrubber,
                newer_count: newest.newer_count,
                selecting,
                library: true,
                in_page: false,
                ..Default::default()
            }));
        }

        if !selecting && term.is_empty() {
            content.extend(first::access_off(b, "photos"));
        }

        let count_line = if let Some(sentence) = restore_line.filter(|_| !selecting) {
            sentence
        } else if let Some(coming) = coming {
            coming
        } else if newest.total > 0 && !selecting {
            gallery::counted(newest.total, newest.videos)
        } else if rows.is_empty()
            && term.is_empty()
            && !only_starred
            && first::refused(b.door, "photos")
        {
            words::photos_count(EN, 0)
        } else {
            String::new()
        };
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let mut sel_actions = selection_actions(b, &picked, false);
        sel_actions.insert(
            0,
            blocks::menu_item(
                &mut b.sel,
                "selection/send",
                &shared::kit_share(EN),
                Handler::Tag("selection/send".to_owned()),
            ),
        );
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = photos_band(b, PHOTOS);

        let mut frame = room(wire::RoomKind::AppPlace, PHOTOS);
        frame = if term.is_empty() {
            frame.title(&words::title(EN)).subtitle(&count_line)
        } else {
            frame.title(&words::search_title(EN))
        };
        if term.is_empty() && !rows.is_empty() {
            frame = frame.filter_select(&mut b.sel, filter_menu, Vec::new(), b.ui);
        } else if only_starred {
            frame = frame.filter(&mut b.sel, filter_menu, Vec::new(), b.ui);
        }
        if term.is_empty() {
            if !selecting {
                frame = frame.lead(wire::RoomKey {
                    selector_id: b
                        .sel
                        .on("header/utilities", Handler::Open(UTILITIES.to_owned())),
                    role: wire::RoomKeyRole::Verb as i32,
                    label: words::section_utilities(EN),
                    icon: "ChevronRight".to_owned(),
                    enabled: true,
                    ..Default::default()
                });
            }
            let camera = b.door.has_camera();
            let add = add_menu(&mut b.sel, camera);
            frame = frame.add_menu(&mut b.sel, "header/add", &words::add_photo(EN), add);
        }
        let frame = frame
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, sel_actions);
        if importing && content.is_empty() {
            frame.loading().build()
        } else {
            frame.ready(content).build()
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::attachments::on(e, tag, input, "") {
            return outcome;
        }
        if let Some(out) = handle_nav(e, tag) {
            return out;
        }
        if tag == "selection/send" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            return send::send(e, &ids);
        }
        if let Input::Canvas(wire::room_canvas_event::Kind::PhotoScrub(scrubbed)) = input {
            self.window = Some(scrubbed.position.saturating_sub(1));
            return Outcome::default();
        }
        if let Input::Canvas(wire::room_canvas_event::Kind::PhotoZoom(z)) = input {
            let next = wire::RoomPhotoZoom::try_from(z.zoom).unwrap_or(wire::RoomPhotoZoom::Months);
            self.zoom = Some(next);
            save_zoom(e.door, next);
            return Outcome::default();
        }
        grid_action(e, tag, &mut self.loaded)
    }
}

/// A photo's moment where it was taken, `YYYY-MM-DDTHH:MM`: from the file's own UTC offset when it
/// gave one, else in this phone's zone.
pub(super) fn taken_wall(door: &dyn Door, instant: &str, offset_min: Option<i64>) -> String {
    let there = offset_min
        .zip(centraid_vault::time::recurrence::parse_instant_ms(instant))
        .map(|(offset, ms)| {
            centraid_vault::clock::format_iso_ms(ms + offset * 60_000)[..16].to_owned()
        });
    there
        .or_else(|| door.wall_time(instant))
        .unwrap_or_else(|| instant.to_owned())
}

fn capture_local(door: &dyn Door, photo: &reads::PhotoDetail) -> String {
    taken_wall(
        door,
        photo.taken_at.as_deref().unwrap_or(&photo.created_at),
        photo.offset_min,
    )
}

/// The one place a photo's coordinates are printed, behind the member's own tap.
fn exact_location(lat: Option<f64>, lon: Option<f64>) -> Option<String> {
    let (lat, lon) = (lat?, lon?);
    (lat.is_finite() && lon.is_finite()).then(|| format!("{lat:.5}, {lon:.5}"))
}

fn copy_name(photo: &reads::PhotoDetail) -> String {
    let stem = if photo.title.trim().is_empty() {
        words::kind_photo(EN)
    } else {
        photo.title.trim().to_owned()
    };
    format!("{stem}.{}", format_name(&photo.media_type).to_lowercase())
}

/// Share one photo: the photo's file as this phone holds it, handed to the system share sheet.
pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    send::send(e, std::slice::from_ref(&id.to_owned()))
}

pub(super) fn original(e: &mut Event<'_>, id: &str) -> Outcome {
    match stored(e.door, id) {
        Ok(photo) => super::export::download_original(e, &photo.blob),
        Err(why) => Outcome::refuse(&why),
    }
}

fn stored(door: &dyn Door, id: &str) -> Result<reads::PhotoDetail, String> {
    let reader = door.reader().map_err(|_| shared::read_failed(EN))?;
    let found = reader
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .map_err(|_| shared::read_failed(EN))?;
    found
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| words::not_found(EN))
}

/// The most the content door answers for at once.
const URLS_AT_ONCE: usize = 100;

fn located(door: &dyn Door, refs: Vec<wire::ContentRef>) -> Vec<wire::ContentUrl> {
    match door.call(&wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs,
        })),
    }) {
        Ok(wire::Response {
            kind: Some(wire::response::Kind::ContentUrls(answer)),
        }) => answer.urls,
        _ => Vec::new(),
    }
}

fn held_whole(url: &wire::ContentUrl) -> bool {
    let held = url.path.as_deref().is_some_and(|path| !path.is_empty());
    match url.source() {
        wire::ContentSource::Store => held && url.os_ref.is_empty(),
        wire::ContentSource::OsLibrary => !held && !url.os_ref.is_empty(),
        _ => false,
    }
}

/// Where this phone has the photos' own bytes, by photo; one it has not whole is left out.
fn originals_at(
    door: &dyn Door,
    photos: &[reads::PhotoDetail],
) -> BTreeMap<String, wire::ContentUrl> {
    let mut found = BTreeMap::new();
    for photos in photos.chunks(URLS_AT_ONCE) {
        let refs = photos
            .iter()
            .map(|photo| wire::ContentRef {
                content_id: photo.blob.clone(),
                owner_type: "photo".to_owned(),
                owner_id: photo.id.clone(),
                picture: false,
                tile: false,
            })
            .collect();
        for url in located(door, refs) {
            if held_whole(&url)
                && let Some(photo) = photos.iter().find(|photo| photo.blob == url.content_id)
            {
                found.insert(photo.id.clone(), url);
            }
        }
    }
    found
}

fn original_at(door: &dyn Door, photo: &reads::PhotoDetail) -> Option<wire::ContentUrl> {
    originals_at(door, std::slice::from_ref(photo)).remove(&photo.id)
}

struct PhotoViewer {
    gallery: Gallery,
    id: String,
    scope: Scope,
    details_open: bool,
    original_error: Option<String>,
    live: live::Live,
}

impl PhotoViewer {
    fn attachment(&self, b: &mut Build<'_>) -> Option<wire::Room> {
        if self.scope != Scope::Library {
            return None;
        }
        let (photo, calendar) = b
            .run(&reads::ATTACHED_BY_ID, &Args::new().text("id", &self.id))
            .ok()?
            .rows
            .into_iter()
            .next()?;
        if calendar.is_some_and(|id| super::calendar::hidden_calendars(b.door).contains(&id)) {
            return None;
        }
        let current = wire::RoomMedia {
            kind: media_kind(&photo.form) as i32,
            thumb: Some(wire::RoomThumb {
                r#ref: photo.id,
                alt: photo.title.clone(),
                ..Default::default()
            }),
            aspect_milli: aspect_milli(photo.width, photo.height),
            duration_label: format_duration(photo.duration_s),
            ..Default::default()
        };
        b.sel.on(
            "viewer/original-unavailable",
            Handler::Tag("original:unavailable".to_owned()),
        );
        let viewer = wire::RoomPhotoViewer {
            title: photo.title,
            count: 1,
            current: Some(current),
            original_error: self.original_error.clone().unwrap_or_default(),
            owns_chrome: true,
            close_selector_id: "back".to_owned(),
            ..Default::default()
        };
        Some(
            room(wire::RoomKind::PushedPage, &self.key())
                .title(&viewer.title)
                .back_from(b, &words::title(EN))
                .ready(vec![blocks::photo_grid(wire::RoomPhotoGrid {
                    viewer: Some(viewer),
                    ..Default::default()
                })])
                .build(),
        )
    }
}

impl RoomScreen for PhotoViewer {
    fn key(&self) -> String {
        self.scope.photo(&self.id)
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
            if let Some(viewer) = self.attachment(b) {
                return viewer;
            }
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &words::not_found(EN),
                    None,
                )])
                .build();
        };

        let position = match self
            .gallery
            .position(b, &self.scope, &photo.id, photo.archived)
        {
            Ok(position) => position,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&photo.title)
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let local = capture_local(b.door, &photo);
        let mut details_blocks = Vec::new();
        if self.details_open {
            if let (Some(source_id), Some(source_title)) = (
                photo.edited_from.as_deref(),
                photo.edited_from_title.as_deref(),
            ) {
                let source = blocks::fact(
                    &words::fact_edited_from(EN),
                    source_title,
                    wire::RoomFactKind::Text,
                );
                details_blocks.push(blocks::facts(vec![blocks::fact_actions(
                    &mut b.sel,
                    source,
                    "fact/edited-from",
                    Some(Handler::Open(format!("photos/photo/{source_id}"))),
                    None,
                )]));
            }
            let mut kept_in = Vec::new();
            if photo
                .companion_blob
                .as_deref()
                .is_some_and(|blob| !blob.is_empty())
            {
                let paired = photo
                    .companion_media_type
                    .as_deref()
                    .filter(|m| !m.is_empty())
                    .map(format_name)
                    .unwrap_or_else(|| words::kind_photo(EN));
                kept_in.push(blocks::fact(
                    &words::fact_paired_copy(EN),
                    &paired,
                    wire::RoomFactKind::Text,
                ));
            }
            if !kept_in.is_empty() {
                details_blocks.push(blocks::inline_facts(kept_in));
            }
            if let Ok(att) = b.all(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            ) {
                let items: Vec<_> = att
                    .iter()
                    .map(|item| {
                        super::attachments::item(
                            &mut b.sel,
                            item,
                            Handler::Open(super::home::route_for_entity(&item.kind, &item.id)),
                            "photos",
                        )
                    })
                    .collect();
                let add_menu = super::attachments::add_menu(b);
                details_blocks.push(blocks::attachments(items, Some(add_menu)));
            }

            details_blocks.push(super::person_links::section(
                b,
                &self.id,
                super::person_links::Tie::Depicts,
            ));
            if let Ok(connected) = super::link_picker::connected(b, &self.id) {
                details_blocks.extend(connected.linked);
                details_blocks.extend(connected.around);
            }

            if let Ok(rev) = b.run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            ) && let Some(head) = rev.rows.first()
                && head.count > 0
            {
                details_blocks.push(blocks::earlier_versions(
                    &mut b.sel,
                    u32::try_from(head.count).unwrap_or(u32::MAX),
                    Handler::Open(format!("photos/photo/{}/versions", self.id)),
                ));
            }

            if let Some(label) = photo.arrived_label.as_deref() {
                let line = fill(&shared::origin_line(EN), &[("label", label)]);
                details_blocks.push(blocks::origin(&mut b.sel, &line, None));
            }
        }

        let page = Scope::Library.photo(&self.id);
        let recorded = super::location::recorded(b, &self.id);
        let mut menu = ItemMenu::new(&mut b.sel, "viewer/menu", &self.id)
            .location(recorded)
            .tag()
            .link()
            .own(
                "album",
                &words::menu_add_to_album(EN),
                "Layers",
                Handler::Open(format!("{page}/albums")),
            )
            .own(
                "place",
                &words::menu_set_place(EN),
                "MapPin",
                Handler::Open(format!("{page}/place")),
            );
        if photo.form == "photo" {
            menu = menu.own(
                "edited-copy",
                &words::edited_copy_action(EN),
                "Copy",
                Handler::Open(format!("{page}/edited-copy")),
            );
        }
        if photo.form != "video" {
            menu = menu.widget();
        }
        let (archive_label, archive_tag) = if photo.archived {
            (words::verb_unarchive(EN), "unarchive")
        } else {
            (words::verb_archive(EN), "archive")
        };
        let mut menu = menu.own(
            "slideshow",
            &words::menu_slideshow(EN),
            "Play",
            Handler::Open(self.scope.slideshow(&self.id)),
        );
        if original_at(b.door, &photo).is_none() {
            menu = menu.own(
                "download",
                &words::menu_download(EN),
                "Download",
                item_menu::download(&self.id),
            );
        }
        let menu = menu
            .own(
                "archive",
                &archive_label,
                "Archive",
                Handler::Tag(archive_tag.to_owned()),
            )
            .history(&page)
            .build();

        let mut current = blocks::media(
            &mut b.sel,
            "viewer/media",
            media_kind(&photo.form),
            wire::RoomThumb {
                r#ref: photo.id.clone(),
                alt: photo.title.clone(),
                ..Default::default()
            },
            Handler::Tag("details:toggle".to_owned()),
        );
        current.aspect_milli = aspect_milli(photo.width, photo.height);
        current.duration_label = format_duration(photo.duration_s);

        let verb =
            |sel: &mut Sel, id: &str, label: &str, icon: &str, handler: Handler, on: bool| {
                wire::RoomPhotoVerb {
                    action: Some(blocks::action(
                        sel,
                        &format!("viewer/verb/{id}"),
                        label,
                        icon,
                        handler,
                    )),
                    on,
                }
            };
        let toolbar = vec![
            verb(
                &mut b.sel,
                "send",
                &shared::kit_share(EN),
                "Share",
                item_menu::share(&self.id),
                false,
            ),
            verb(
                &mut b.sel,
                "star",
                &item_menu::star_label(photo.starred),
                "Star",
                item_menu::star(&self.id, photo.starred),
                photo.starred,
            ),
            verb(
                &mut b.sel,
                "info",
                &words::verb_info(EN),
                "Info",
                Handler::Tag("details:toggle".to_owned()),
                self.details_open,
            ),
            {
                let mut edit = verb(
                    &mut b.sel,
                    "edit",
                    &words::verb_edit(EN),
                    "Pencil",
                    Handler::Open(format!("photos/photo/{}/edit", self.id)),
                    false,
                );
                if let Some(action) = edit.action.as_mut() {
                    action.enabled = ["photo", "video"].contains(&photo.form.as_str());
                }
                edit
            },
            wire::RoomPhotoVerb {
                action: Some(blocks::destructive(
                    &mut b.sel,
                    "viewer/verb/trash",
                    &shared::trash_move(EN),
                    "Trash",
                    Handler::Tag("trash".to_owned()),
                )),
                on: false,
            },
        ];

        let away = away(b.door, &photo.blob);
        let original_error = match away {
            Some(Away::Absent) => String::new(),
            _ => self.original_error.clone().unwrap_or_default(),
        };
        let (original_note, original_load) = match away {
            Some(Away::Coming) => (
                words::original_coming_note(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "viewer/original-load",
                    &words::original_coming_load(EN),
                    "",
                    Handler::Tag("original:load".to_owned()),
                )),
            ),
            Some(Away::Absent) if photo.form == "video" => (words::original_absent_video(EN), None),
            Some(Away::Absent) => (words::original_absent_photo(EN), None),
            None => (String::new(), None),
        };
        let live = self.live.show(
            &mut b.sel,
            b.door,
            photo.motion_blob.as_deref(),
            away.is_some(),
        );
        let tile_selector_id = format!("tile/{}", self.id);
        b.sel
            .on(&tile_selector_id, Handler::Tag("photo:page".to_owned()));
        b.sel.on(
            "viewer/original-unavailable",
            Handler::Tag("original:unavailable".to_owned()),
        );
        let viewer = wire::RoomPhotoViewer {
            tile_selector_id,
            index: u32::try_from(position.index).unwrap_or(u32::MAX),
            count: u32::try_from(position.count).unwrap_or(u32::MAX),
            current: Some(current),
            previous_ref: position.previous.clone().unwrap_or_default(),
            next_ref: position.next.clone().unwrap_or_default(),
            menu: Some(menu.clone()),
            details: details_blocks,
            info: Some(info::build(b, &self.id, &photo, &local, self.details_open)),
            original_note,
            original_load,
            original_error,
            details_open: self.details_open,
            slideshow: false,
            slideshow_interval_ms: 0,
            toolbar,
            title: String::new(),
            subtitle: String::new(),
            close_selector_id: String::new(),
            strip: position.strip(),
            owns_chrome: false,
            live,
        };

        let page_title = long_day(b.door, &local);
        let mut stamp_line = vec![b.door.clock_at(&local)];
        stamp_line.extend(photo.place_title.clone());
        let stamp_line = stamp_line
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");

        let mut built = room(wire::RoomKind::PushedPage, &self.key())
            .title(&page_title)
            .back(&mut b.sel, &words::title(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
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
            owns_chrome: true,
            ..viewer
        };
        built.state = Some(wire::room::State::Ready(wire::RoomReady {
            blocks: vec![blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections: Vec::new(),
                next_page_selector_id: String::new(),
                viewer: Some(viewer),
                ..Default::default()
            })],
        }));
        built
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if tag == "photo:page"
            && let Input::Canvas(wire::room_canvas_event::Kind::PhotoPage(page)) = input
        {
            return match self.gallery.at(e.door, &self.scope, &self.id, page.index) {
                Ok(id) if id == self.id => Outcome::default(),
                Ok(id) => Outcome::swap(&self.scope.photo(&id)),
                Err(why) => Outcome::refuse(&why),
            };
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = self.live.on(e, &self.id, tag) {
            return outcome;
        }
        if tag == info::CAPTION && matches!(input, Input::Text(_)) {
            let caption =
                e.ui.fields
                    .value(info::CAPTION)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
            let act =
                Act::new("entity.retitle", json!({ "id": self.id, "title": caption })).quiet();
            return match e.door.act(&act) {
                Ok(_) => Outcome::default(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        match tag {
            "details:toggle" => {
                self.details_open = !self.details_open;
                Outcome::default()
            }
            "archive" | "unarchive" => {
                let act = if tag == "archive" {
                    Act::new(
                        "flag.set/archived",
                        json!({ "flag": "archived", "ids": [&self.id] }),
                    )
                } else {
                    Act::new(
                        "flag.clear/archived",
                        json!({ "flag": "archived", "ids": [&self.id] }),
                    )
                };
                match e.door.act(&act) {
                    Ok(done) => {
                        let mut out = Outcome::done(&done.sentence, done.undo);
                        if tag == "archive" {
                            out.nav = super::screen::Nav::Pop;
                        }
                        out
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            "place:remove" => {
                let act = Act::new(
                    "photo.set_place",
                    json!({ "id": self.id, "place_id": null }),
                );
                match e.door.act(&act) {
                    Ok(done) => Outcome::done(&done.sentence, done.undo),
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            "place:copy" => {
                let reader = match e.door.reader() {
                    Ok(reader) => reader,
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                let photo = match reader.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
                };
                match photo.and_then(|photo| exact_location(photo.lat, photo.lon)) {
                    Some(text) => super::export::copy(&text, &words::place_copied(EN)),
                    None => Outcome::refuse(&shared::read_failed(EN)),
                }
            }
            "original:unavailable" => {
                self.original_error = Some(shared::original_unavailable(EN));
                Outcome::default()
            }
            "original:load" => {
                self.original_error = None;
                let photo = match stored(e.door, &self.id) {
                    Ok(photo) => photo,
                    Err(why) => return Outcome::refuse(&why),
                };
                match super::export::fetch_original(e, &photo.blob) {
                    Ok(outcome) => outcome,
                    Err(sentence) => {
                        self.original_error = Some(sentence);
                        Outcome::default()
                    }
                }
            }
            "trash" => {
                let mut out = delete_entry(e, std::slice::from_ref(&self.id), true);
                if matches!(out.nav, super::screen::Nav::Stay)
                    && out.status.as_ref().is_some_and(|status| !status.refused)
                {
                    out.nav = super::screen::Nav::Pop;
                }
                out
            }
            _ => Outcome::default(),
        }
    }
}

struct SlideshowStage {
    gallery: Gallery,
    id: String,
    scope: Scope,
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
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::edited_copy_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::edited_copy_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .failed(&mut b.sel, &words::not_found(EN), &shared::kit_done(EN))
                .build();
        };
        if photo.form != "photo" {
            return room(wire::RoomKind::PushedPage, &self.key())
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
        .chevron()
        .strong_title()
        .boxed("card")
        .into_block();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::edited_copy_title(EN))
            .subtitle(&photo.title)
            .small()
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![blocks::prose(&words::edited_copy_body(EN)), action])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::attachments::handle(e, tag, input) {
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
        self.scope.slideshow(&self.id)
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
                    None,
                )])
                .build();
        };
        let position = match self
            .gallery
            .position(b, &self.scope, &photo.id, photo.archived)
        {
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
                ..Default::default()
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
                index: u32::try_from(position.index).unwrap_or(u32::MAX),
                count: u32::try_from(position.count).unwrap_or(u32::MAX),
                current: Some(current),
                previous_ref: position.previous.clone().unwrap_or_default(),
                next_ref: position.next.clone().unwrap_or_default(),
                menu: None,
                details: Vec::new(),
                details_open: false,
                slideshow: true,
                slideshow_interval_ms: SLIDESHOW_INTERVAL_MS,
                toolbar: Vec::new(),
                title: String::new(),
                subtitle: String::new(),
                close_selector_id: String::new(),
                strip: Vec::new(),
                owns_chrome: false,
                info: None,
                original_note: String::new(),
                original_load: None,
                original_error: String::new(),
                live: None,
            }),
            ..Default::default()
        });
        room(wire::RoomKind::Stage, &self.key())
            .ready(vec![grid])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "photo:page"
            && let Input::Canvas(wire::room_canvas_event::Kind::PhotoPage(page)) = input
        {
            match self.gallery.at(e.door, &self.scope, &self.id, page.index) {
                Ok(id) => self.id = id,
                Err(why) => return Outcome::refuse(&why),
            }
        }
        Outcome::default()
    }
}

/// Put photos in an album that is there or, with `made`, in one made by the same tap. One Undo
/// takes the whole of it back.
fn file_in_album(
    e: &mut Event<'_>,
    made: Option<Act>,
    album: &str,
    title: &str,
    ids: &[String],
) -> Outcome {
    let acts: Vec<Act> = made
        .into_iter()
        .chain(ids.iter().map(|id| {
            Act::new(
                "edge.add",
                json!({ "from": album, "rel": "contains", "to": id }),
            )
        }))
        .collect();
    match e.door.act_together(&acts) {
        Ok(undo) => {
            let said = fill(
                &crate::strings::room::acted_added_to(EN),
                &[("place", &super::acted::shortened(title))],
            );
            let mut out = Outcome::done(&said, undo);
            out.nav = super::screen::Nav::Pop;
            out
        }
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

struct PickAlbumForPhoto {
    ids: Vec<String>,
    loaded: usize,
}

impl RoomScreen for PickAlbumForPhoto {
    fn key(&self) -> String {
        match self.ids.as_slice() {
            [id] => format!("photos/photo/{id}/albums"),
            ids => format!("{ALBUMS_FOR}{}", ids.join(",")),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_to_album(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        let albums = match b.pages(&reads::ALBUMS, &Args::new(), self.loaded, LastPage::Keep) {
            Ok(albums) => albums,
            Err(err) => {
                return page
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = vec![
            blocks::row(
                &mut b.sel,
                "albums/new",
                &words::add_album(EN),
                Handler::Tag("new".to_owned()),
            )
            .mark(blocks::glyph_mark("Plus", "photos"))
            .into_block(),
        ];
        if !albums.rows.is_empty() {
            let rows: Vec<_> = albums
                .rows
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
            let mut sec = blocks::section(&mut b.sel, "section/albums", "").blocks(rows);
            if albums.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/albums/more");
            }
            content.push(sec.into_block());
        }
        page.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag == "new" {
            return Outcome::swap(&format!("{NEW_ALBUM_FOR}{}", self.ids.join(",")));
        }
        let Some(album) = tag.strip_prefix("add:") else {
            return Outcome::default();
        };
        let title = super::naming::title_of(e, album);
        file_in_album(e, None, album, &title, &self.ids)
    }
}

/// Only a location shared by the whole selection gets a checkmark.
struct PickPlaceForPhoto {
    photo_id: String,
    present: Vec<reads::SelectedPhoto>,
    loaded: usize,
}

const NO_PLACE: &str = "none";

impl RoomScreen for PickPlaceForPhoto {
    fn key(&self) -> String {
        format!("photos/photo/{}/place", self.photo_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::menu_set_place(EN))
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        if self.present.is_empty() {
            self.present = match edit_targets(b, &self.photo_id) {
                Ok(photos) => photos,
                Err(error) => {
                    return page
                        .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                        .build();
                }
            };
        }
        let places = match b.pages(&reads::PLACES, &Args::new(), self.loaded, LastPage::Keep) {
            Ok(places) => places,
            Err(error) => {
                return page
                    .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let current = |id: Option<&str>| {
            self.present
                .iter()
                .all(|photo| photo.place_id.as_deref() == id)
        };
        let mut row = |id: &str, title: &str, shape: &str, here: bool| {
            blocks::row(
                &mut b.sel,
                &format!("place/{id}"),
                title,
                if here {
                    Handler::Back
                } else {
                    Handler::Tag(format!("set:{id}"))
                },
            )
            .mark(blocks::glyph_mark(shape, "photos"))
            .selected(here)
            .into_block()
        };
        let mut rows: Vec<_> = places
            .rows
            .iter()
            .map(|place| {
                let here = current(Some(&place.id));
                row(&place.id, &place.title, "MapPin", here)
            })
            .collect();
        rows.push(row(
            NO_PLACE,
            &words::unplaced_title(EN),
            "Image",
            current(None),
        ));
        let mut section = blocks::section(&mut b.sel, "section/places", "").blocks(rows);
        if places.next.is_some() {
            section = section.next_page(&mut b.sel, "section/places/more");
        }
        let section = section.into_block();
        let add = blocks::row(
            &mut b.sel,
            "places/new",
            &words::add_place(EN),
            Handler::Tag("new".to_owned()),
        )
        .mark(blocks::glyph_mark("Plus", "photos"))
        .into_block();
        page.ready(vec![add, section]).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
            return Outcome::default();
        }
        if tag == "new" {
            return Outcome::swap(&format!("{NEW_PLACE_FOR}{}", self.photo_id));
        }
        let Some(place) = tag.strip_prefix("set:") else {
            return Outcome::default();
        };
        put_at(e, None, &self.present, (place != NO_PLACE).then_some(place))
    }
}

struct AlbumDetail {
    id: String,
    gallery: Gallery,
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
                    None,
                )])
                .build();
        };
        let scope = Scope::Album(self.id.clone());
        let members = match listed(b, &self.gallery, &scope, self.loaded) {
            Ok(members) => members,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&album.title)
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let add_route = format!("photos/album/{}/add", self.id);
        let empty = members.content.is_empty();
        let mut content = members.content;
        if empty {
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
                Some(add),
            ));
        }

        let mut menu = ItemMenu::new(&mut b.sel, "header/menu", &self.id)
            .own(
                "rename",
                &words::menu_rename(EN),
                "Pencil",
                Handler::Open(super::naming::rename_route(&self.id)),
            )
            .widget()
            .trash(super::trash::move_question("photos", &self.id))
            .build();

        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let actions = selection_actions(b, &picked, false);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&album.title)
            .subtitle(&members.count)
            .back(&mut b.sel, &words::collections_title(EN));
        if !empty {
            let select = blocks::menu_item(
                &mut b.sel,
                "header/select",
                &shared::menu_select(EN),
                Handler::SelectMode(true),
            );
            menu.sections
                .insert(0, blocks::menu_section("", vec![select]));
        }
        page.menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .key(
                &mut b.sel,
                "header/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_to_album(EN),
                Handler::Open(add_route),
            )
            .selection(&mut b.sel, b.ui, &sel_label, actions)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        grid_action(e, tag, &mut self.loaded)
    }
}

/// The picker (PhotosPicker): the library as a grid to choose many from, the album's own photos
/// marked already in it, and "Add N" for the chosen ones.
struct AddPhotosToAlbum {
    album_id: String,
    gallery: Gallery,
    loaded: usize,
}

impl RoomScreen for AddPhotosToAlbum {
    fn key(&self) -> String {
        format!("photos/album/{}/add", self.album_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let album_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &self.album_id),
            )
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.title)
            .unwrap_or_default();
        let title = fill(&words::picker_title(EN), &[("title", &album_title)]);
        let library = match b.pages(
            &reads::LIBRARY_GRID,
            &Args::new(),
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&title)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if !b.ui.selecting() {
            b.ui.select_mode(true);
        }
        let filed = match self.gallery.list(b, &Scope::Album(self.album_id.clone())) {
            Ok(filed) => filed.ids.iter().cloned().collect::<BTreeSet<_>>(),
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&title)
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if library.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Image", "photos"),
                &words::empty_library_title(EN),
                None,
            ));
        } else {
            let mut tiles = Vec::new();
            let mut any_already = false;
            for photo in library.rows.iter().rev() {
                let already = filed.contains(&photo.id);
                let label = if photo.title.is_empty() {
                    words::kind_photo(EN)
                } else {
                    photo.title.clone()
                };
                any_already |= already;
                let (handler, a11y, selected) = if already {
                    (
                        Handler::Tag("already".to_owned()),
                        format!("{label}, {}", words::picker_already(EN)),
                        false,
                    )
                } else {
                    (
                        Handler::Pick(photo.id.clone()),
                        label.clone(),
                        b.ui.is_picked(&photo.id),
                    )
                };
                tiles.push(wire::RoomPhotoTile {
                    selector_id: b.sel.on(format!("tile/{}", photo.id), handler),
                    kind: tile_kind(&photo.form) as i32,
                    thumb: Some(wire::RoomThumb {
                        r#ref: photo.id.clone(),
                        alt: label,
                        ..Default::default()
                    }),
                    duration_label: format_duration(photo.duration_s),
                    starred: photo.starred,
                    selected,
                    a11y_label: a11y,
                    existing: already,
                    original_coming: false,
                    badge: String::new(),
                });
            }
            let next_page_selector_id = if library.next.is_some() {
                b.sel.next_page("grid/more", "grid")
            } else {
                String::new()
            };
            if any_already {
                content.push(blocks::legend("Check", &words::picker_already(EN)));
            }
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections: vec![wire::RoomPhotoSection {
                    heading: String::new(),
                    tiles,
                    ..Default::default()
                }],
                next_page_selector_id,
                viewer: None,
                selecting: true,
                library: true,
                ..Default::default()
            }));
        }
        let chosen = b.ui.picked_count() as u64;
        let mut frame = room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        if !library.rows.is_empty() {
            let mut add = blocks::action(
                &mut b.sel,
                "picker/add",
                &if chosen == 0 {
                    words::picker_add_none(EN)
                } else {
                    words::picker_add(EN, chosen)
                },
                "",
                Handler::Tag("add".to_owned()),
            );
            add.enabled = chosen > 0;
            frame = frame
                .foot(add)
                .foot_text(&words::picker_chosen(EN, chosen), &words::picker_note(EN))
                .foot_intro();
        }
        frame.ready(content).build()
    }

    fn unsaved(&self, ui: &super::ui::Ui) -> bool {
        ui.picked_count() > 0
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag != "add" {
            return Outcome::default();
        }
        let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
        if ids.is_empty() {
            return Outcome::default();
        }
        let title = super::naming::title_of(e, &self.album_id);
        let out = file_in_album(e, None, &self.album_id, &title, &ids);
        if out.status.as_ref().is_some_and(|status| !status.refused) {
            e.ui.select_mode(false);
        }
        out
    }
}

#[derive(Default)]
struct NewAlbumForm {
    photos: Vec<String>,
    loaded_draft: bool,
    drafted: bool,
    error: Option<String>,
}

impl RoomScreen for NewAlbumForm {
    fn key(&self) -> String {
        if self.photos.is_empty() {
            NEW_ALBUM.to_owned()
        } else {
            format!("{NEW_ALBUM_FOR}{}", self.photos.join(","))
        }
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
        .required();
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
        let block = form::ready_to_type(
            form::form(vec![field.build()], Vec::new(), Save::Explicit(save)),
            true,
        );
        room(wire::RoomKind::Sheet, &self.key())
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
                    "fields": {"route": self.key(), "name": name},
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
            let out = if self.photos.is_empty() {
                e.door
                    .act(&act)
                    .map_or_else(|refused| Outcome::refuse(&refused.0), committed_pop)
            } else {
                file_in_album(e, Some(act), &id, &name, &self.photos)
            };
            if out.status.as_ref().is_none_or(|status| !status.refused)
                && let Some(key) = draft_key(e.door, "album")
            {
                let _ = e.door.device_delete(&key);
            }
            return out;
        }
        Outcome::default()
    }
}

struct Collections {
    gallery: Gallery,
    loaded: usize,
}

impl RoomScreen for Collections {
    fn key(&self) -> String {
        COLLECTIONS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let gallery = self.gallery.clone();
        if let Some(found) = search_view::page(
            b,
            COLLECTIONS,
            search_view::Results {
                title: &words::collections_title(EN),
                placeholder: &words::search_placeholder(EN),
                kinds: SEARCHED,
                hue: "photos",
            },
            photos_band,
            |b| search_content(b, &gallery, false, false),
        ) {
            return found;
        }
        let read = b
            .run(&reads::SHELF_COUNTS, &Args::new())
            .and_then(|shelves| {
                let albums = b.pages(&reads::ALBUMS, &Args::new(), self.loaded, LastPage::Keep)?;
                let counts = album_tallies(b, self.loaded)?;
                Ok((shelves.rows, albums, counts))
            });
        let (shelves, albums, album_counts) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, COLLECTIONS)
                    .title(&words::collections_title(EN))
                    .band(photos_band(b, COLLECTIONS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let of = |key: &str| shelves.iter().find(|row| row.kind == key);
        let pinned = [
            (
                "starred",
                words::filter_starred(EN),
                glyph("Star", "photos"),
                SHELF_STARRED,
            ),
            (
                "archived",
                words::shelf_archived(EN),
                glyph("Archive", "photos"),
                SHELF_ARCHIVED,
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
                of(key).map_or(0, |row| row.count),
                of(key).and_then(|row| row.cover.as_deref()),
                mark,
                Handler::Open(route.to_owned()),
            )
        })
        .collect();
        let mut content: Vec<wire::RoomBlock> =
            on_this_day::section(b).ok().flatten().into_iter().collect();
        content.push(
            blocks::section(&mut b.sel, "section/pinned", &words::section_pinned(EN))
                .style(wire::RoomSectionStyle::Title)
                .blocks(vec![blocks::photo_shelves(pinned)])
                .into_block(),
        );

        let empty = albums.rows.is_empty();
        let new_album = blocks::action(
            &mut b.sel,
            if empty { "empty/add" } else { "albums/new" },
            &words::add_album(EN),
            "Plus",
            Handler::Open(NEW_ALBUM.to_owned()),
        );
        let sec = blocks::section(&mut b.sel, "section/albums", &words::section_albums(EN))
            .style(wire::RoomSectionStyle::Title);
        let mut sec = if empty {
            sec.block(blocks::action_stack(vec![new_album]))
        } else {
            sec.trailing(new_album).block(blocks::photo_shelves(
                albums
                    .rows
                    .iter()
                    .map(|album| {
                        let tally = album_counts.iter().find(|tally| tally.album == album.id);
                        shelf(
                            &mut b.sel,
                            &format!("album/{}", album.id),
                            &album.title,
                            tally.map_or(0, |tally| tally.count),
                            tally.map(|tally| tally.cover.as_str()),
                            glyph("Layers", "photos"),
                            Handler::Open(format!("photos/album/{}", album.id)),
                        )
                    })
                    .collect(),
            ))
        };
        if albums.next.is_some() {
            sec = sec.next_page(&mut b.sel, "section/albums/more");
        }
        content.push(sec.into_block());

        content.push(utilities(b, &words::section_utilities(EN)));

        let band = photos_band(b, COLLECTIONS);
        room(wire::RoomKind::AppPlace, COLLECTIONS)
            .title(&words::collections_title(EN))
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        handle_nav(e, tag).unwrap_or_default()
    }
}

/// The tallies of the first `loaded` albums. An empty album has no tally and both reads go by
/// album id, so as many tallies reach at least as far as the albums do.
fn album_tallies(
    b: &mut Build<'_>,
    loaded: usize,
) -> Result<Vec<reads::AlbumTally>, super::door::Refused> {
    b.pages(&reads::ALBUM_COUNTS, &Args::new(), loaded, LastPage::Keep)
        .map(|answer| answer.rows)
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
            ..Default::default()
        }),
        glyph: Some(mark),
        ..Default::default()
    }
}

/// A pinned shelf opened from Collections: the starred, archived or video photos, or the ones
/// without a place, as a grid.
struct ShelfPage {
    scope: Scope,
    gallery: Gallery,
    loaded: usize,
}

impl RoomScreen for ShelfPage {
    fn key(&self) -> String {
        match self.scope {
            Scope::Archived => SHELF_ARCHIVED,
            Scope::Videos => SHELF_VIDEOS,
            Scope::Unplaced => UNPLACED,
            _ => SHELF_STARRED,
        }
        .to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (title, back) = match self.scope {
            Scope::Archived => (words::shelf_archived(EN), words::collections_title(EN)),
            Scope::Videos => (words::filter_videos(EN), words::collections_title(EN)),
            Scope::Unplaced => (words::unplaced_title(EN), words::places_title(EN)),
            _ => (words::filter_starred(EN), words::collections_title(EN)),
        };
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .back(&mut b.sel, &back);
        let shelf = match listed(b, &self.gallery, &self.scope, self.loaded) {
            Ok(shelf) => shelf,
            Err(err) => {
                return page
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if shelf.content.is_empty() {
            let message = match self.scope {
                Scope::Videos => words::empty_videos(EN),
                Scope::Archived => words::empty_archived(EN),
                Scope::Unplaced => words::empty_unplaced(EN),
                _ => words::empty_starred(EN),
            };
            return page
                .ready(vec![blocks::empty(
                    glyph("Image", "photos"),
                    &message,
                    None,
                )])
                .build();
        }
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let actions = selection_actions(b, &picked, matches!(self.scope, Scope::Archived));
        let label = words::selected_count(EN, picked.len() as u64);
        page.subtitle(&shelf.count)
            .key(
                &mut b.sel,
                "header/select",
                wire::RoomKeyRole::Verb,
                "",
                &shared::menu_select(EN),
                Handler::SelectMode(true),
            )
            .selection(&mut b.sel, b.ui, &label, actions)
            .ready(shelf.content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        grid_action(e, tag, &mut self.loaded)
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
        let read = b
            .pages(&reads::PLACES, &Args::new(), self.loaded, LastPage::Keep)
            .and_then(|places| {
                let tallies = b.run(&reads::PLACE_COUNTS, &Args::new())?;
                let unplaced = b.run(&reads::UNPLACED_COUNT, &Args::new())?;
                Ok((
                    places,
                    tallies.rows,
                    unplaced.rows.first().map_or(0, |row| row.count),
                ))
            });
        let (answer, tallies, unplaced) = match read {
            Ok(read) => read,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, PLACES)
                    .title(&words::places_title(EN))
                    .back(&mut b.sel, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let tally = |id: &str| tallies.iter().find(|tally| tally.place == id);
        let mut content = Vec::new();
        if answer.rows.is_empty() && unplaced == 0 {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::add_place(EN),
                "Plus",
                Handler::Open(NEW_PLACE.to_owned()),
            );
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::empty_places_body(EN),
                Some(add),
            ));
            return room(wire::RoomKind::PushedPage, PLACES)
                .title(&words::places_title(EN))
                .back(&mut b.sel, &words::collections_title(EN))
                .ready(content)
                .build();
        }
        if !answer.rows.is_empty() {
            let cards: Vec<_> = answer
                .rows
                .iter()
                .map(|place| {
                    let id = &place.id;
                    let found = tally(id);
                    let mut card = shelf(
                        &mut b.sel,
                        &format!("place/{id}"),
                        &place.title,
                        found.map_or(0, |tally| tally.count),
                        found.map(|tally| tally.cover.as_str()),
                        glyph("MapPin", "photos"),
                        Handler::Open(format!("photos/place/{id}")),
                    );
                    card.count_label = found.map_or_else(
                        || words::count_empty(EN),
                        |tally| words::photos_count(EN, tally.count as u64),
                    );
                    if place.title.trim().is_empty() {
                        card.action = Some(blocks::action(
                            &mut b.sel,
                            &format!("place/{id}/name"),
                            &words::places_name_this(EN),
                            "",
                            Handler::Open(super::naming::rename_route(id)),
                        ));
                    }
                    card
                })
                .collect();
            let mut grid = blocks::photo_shelves(cards);
            if let Some(wire::room_block::Kind::PhotoShelves(shelves)) = grid.kind.as_mut() {
                shelves.layout = wire::RoomPhotoShelvesLayout::Grid as i32;
            }
            content.push(grid);
            if answer.next.is_some() {
                content.push(
                    blocks::section(&mut b.sel, "section/places", "")
                        .next_page(&mut b.sel, "section/places/more")
                        .into_block(),
                );
            }
        }
        if unplaced > 0 {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "places/unplaced",
                    &words::places_unplaced(EN, unplaced as u64),
                    Handler::Open(UNPLACED.to_owned()),
                )
                .amount(&words::places_open_them(EN), wire::RoomTone::Neutral)
                .boxed("card")
                .into_block(),
            );
        }

        room(wire::RoomKind::PushedPage, PLACES)
            .title(&words::places_title(EN))
            .back(&mut b.sel, &words::collections_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(out) = handle_nav(e, tag) {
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
    gallery: Gallery,
    loaded: usize,
}

impl PlaceDetail {
    /// The photos taken here, as a grid the page scrolls with, and how many there are.
    fn photos(&self, b: &mut Build<'_>) -> Result<Listed, super::door::Refused> {
        let scope = Scope::Place(self.id.clone());
        let here = self.gallery.list(b, &scope)?;
        if here.ids.is_empty() {
            return Ok(Listed::default());
        }
        let shown = &here.ids[..here.ids.len().min(self.loaded)];
        let tiles = gallery::tiles(b, shown)?;
        let mut grid = grid_of(b, &tiles, &scope, false, String::new());
        if let Some(wire::room_block::Kind::PhotoGrid(grid)) = grid.kind.as_mut() {
            grid.in_page = true;
        }
        let mut content = vec![grid];
        if shown.len() < here.ids.len() {
            content.push(
                blocks::section(&mut b.sel, "section/photos", "")
                    .next_page(&mut b.sel, "section/photos/more")
                    .into_block(),
            );
        }
        Ok(Listed {
            count: gallery::counted(here.ids.len(), here.videos),
            content,
        })
    }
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
                    None,
                )])
                .build();
        };

        let photos = match self.photos(b) {
            Ok(photos) => photos,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&place.title)
                    .back(&mut b.sel, &words::places_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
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

        if photos.content.is_empty()
            && events.is_empty()
            && workouts.is_empty()
            && touches.is_empty()
        {
            content.push(blocks::empty(
                glyph("MapPin", "photos"),
                &words::empty_place_body(EN),
                None,
            ));
        } else {
            content.extend(photos.content);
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
                        .meta(&super::said::day(EN, b.door, &ev.at))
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
                        .meta(&super::said::day(EN, b.door, &w.at))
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
                            .meta(&super::said::day(EN, b.door, &t.at))
                            .mark(blocks::glyph_mark("User", "people"))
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

        let menu = ItemMenu::new(&mut b.sel, "header/menu", &self.id)
            .own(
                "rename",
                &words::menu_rename(EN),
                "Pencil",
                Handler::Open(super::naming::rename_route(&self.id)),
            )
            .own(
                "merge",
                &words::menu_merge(EN),
                "GitBranch",
                Handler::Open(format!("photos/place/{}/merge", self.id)),
            )
            .build();

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&place.title)
            .subtitle(&photos.count)
            .back(&mut b.sel, &words::places_title(EN))
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct NewPlaceForm {
    photo: Option<String>,
    targets: Vec<reads::SelectedPhoto>,
    loaded: bool,
    drafted: bool,
    error: Option<String>,
}

fn commit_selection(e: &Event<'_>, acts: &[Act], sentence: &str) -> Outcome {
    if acts.is_empty() {
        return Outcome::pop();
    }
    match e.door.act_together(acts) {
        Ok(undo) => Outcome {
            nav: super::screen::Nav::Pop,
            ..Outcome::done(sentence, undo)
        },
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// Place creation and the changed assignments share one Undo. Do not change file coordinates.
fn put_at(
    e: &Event<'_>,
    made: Option<Act>,
    photos: &[reads::SelectedPhoto],
    place: Option<&str>,
) -> Outcome {
    if photos.is_empty() {
        return Outcome::refuse(&words::not_found(EN));
    }
    let mut assignments = photos
        .iter()
        .filter(|photo| photo.place_id.as_deref() != place)
        .map(|photo| {
            Act::new(
                "photo.set_place",
                json!({
                    "id": photo.id, "place_id": place, "expected_rev": photo.revision,
                }),
            )
        });
    if made.is_none() && photos.len() == 1 {
        return assignments.next().map_or_else(Outcome::pop, |act| {
            e.door
                .act(&act)
                .map_or_else(|error| Outcome::refuse(&error.0), committed_pop)
        });
    }
    let acts: Vec<_> = made.into_iter().chain(assignments).collect();
    commit_selection(e, &acts, &words::place_set(EN))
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
            "fields": {"route": self.key(), "name": name, "address": address},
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
        self.photo.as_ref().map_or_else(
            || NEW_PLACE.to_owned(),
            |photo| format!("{NEW_PLACE_FOR}{photo}"),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.targets.is_empty()
            && let Some(ids) = &self.photo
        {
            self.targets = match edit_targets(b, ids) {
                Ok(targets) => targets,
                Err(error) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::new_place_title(EN))
                        .back(&mut b.sel, &shared::kit_dismiss(EN))
                        .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                        .build();
                }
            };
        }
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
        .required();
        if let Some(err) = &self.error {
            name_field = name_field.error(err);
        }
        let name_val = b.ui.fields.value("name").unwrap_or("").to_owned();
        let (name_field, free) = super::naming::judged(b, "place", &name_val, None, name_field);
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
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: free && !name_val.trim().is_empty(),
                dirty: !name_val.is_empty(),
                drafted: self.drafted,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Tag("cancel".to_owned()),
            },
        );
        let block = form::ready_to_type(
            form::form(
                vec![name_field.build(), addr_field.build()],
                Vec::new(),
                Save::Explicit(save),
            ),
            true,
        );
        room(wire::RoomKind::Sheet, &self.key())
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
        if let Some(id) = tag.strip_prefix("use:") {
            self.clear_draft(e.door);
            return match &self.photo {
                Some(_) => put_at(e, None, &self.targets, Some(id)),
                None => Outcome::swap(&format!("photos/place/{id}")),
            };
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
            let act = Act::new("place.add", input);
            let out = match &self.photo {
                Some(_) => put_at(e, Some(act), &self.targets, Some(&id)),
                None => e
                    .door
                    .act(&act)
                    .map_or_else(|refused| Outcome::refuse(&refused.0), committed_pop),
            };
            if out.status.as_ref().is_none_or(|status| !status.refused) {
                self.clear_draft(e.door);
            }
            return out;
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
                        Handler::Open(super::naming::merge_route("place", &self.id, &target.id)),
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

/// "Always keep on this phone": a switch per album; a kept album's photos are never in a batch.
fn keep_section(b: &mut Build<'_>, loaded: usize) -> Result<Vec<wire::RoomBlock>, String> {
    let kept = kept_album_ids(b.door)?;
    let failed = |_| words::free_up_space_failed(EN);
    let albums = b
        .pages(&reads::ALBUMS, &Args::new(), loaded, LastPage::Keep)
        .map_err(failed)?;
    if albums.rows.is_empty() {
        return Ok(Vec::new());
    }
    let counts = album_tallies(b, loaded).map_err(failed)?;
    let rows: Vec<wire::RoomBlock> = albums
        .rows
        .iter()
        .map(|album| {
            let count = counts
                .iter()
                .find(|tally| tally.album == album.id)
                .map_or(0, |tally| tally.count);
            let meta = if count == 0 {
                words::count_empty(EN)
            } else {
                words::photos_count(EN, count as u64)
            };
            blocks::row(
                &mut b.sel,
                &format!("free-space/keep/{}", album.id),
                &album.title,
                Handler::Tag(format!("free-space:keep:{}", album.id)),
            )
            .meta(&meta)
            .toggle(kept.contains(&album.id))
            .into_block()
        })
        .collect();
    let mut section = blocks::section(&mut b.sel, "section/keep", &words::keep_section(EN))
        .style(wire::RoomSectionStyle::Title)
        .blocks(rows);
    if albums.next.is_some() {
        section = section.next_page(&mut b.sel, "section/keep/more");
    }
    Ok(vec![
        section.into_block(),
        blocks::prose(&words::keep_section_note(EN)),
    ])
}

struct FreeSpaceReview {
    pending: Option<Vec<wire::Releasable>>,
    albums_loaded: usize,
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
        let Some((_, size)) = release_totals(&items) else {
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
        let Ok(keep) = keep_section(b, self.albums_loaded) else {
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
        let page = room(wire::RoomKind::PushedPage, FREE_SPACE)
            .title(&words::free_up_space_title(EN))
            .back(&mut b.sel, &words::title(EN));
        let (mut content, page) = if items.is_empty() {
            (
                vec![blocks::explained(
                    glyph("Image", "photos"),
                    &words::free_up_space_empty(EN),
                    &words::free_up_space_eligibility(EN),
                    None,
                )],
                page,
            )
        } else {
            let count = words::photos_count(EN, photo_count as u64);
            let size_label = format_bytes(size);
            let summary = fill(
                &words::free_up_space_batch(EN),
                &[("count", &count), ("size", &size_label)],
            );
            let mut action = blocks::action(
                &mut b.sel,
                "free-space/delete",
                &words::free_up_space_title(EN),
                "",
                Handler::Tag("free-space:delete".to_owned()),
            );
            action.primary = true;
            (
                vec![
                    blocks::prose(&words::free_up_space_eligibility(EN)),
                    blocks::prose(&summary),
                ],
                page.foot(action),
            )
        };
        content.extend(keep);
        page.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "next:section/keep" {
            self.albums_loaded = self.albums_loaded.saturating_add(50);
            return Outcome::default();
        }
        if let Some(album) = tag.strip_prefix("free-space:keep:") {
            let keep = match kept_album_ids(e.door) {
                Ok(kept) => !kept.contains(album),
                Err(sentence) => return Outcome::refuse(&sentence),
            };
            return match set_album_kept(e.door, album, keep) {
                Ok(()) => Outcome::default(),
                Err(sentence) => Outcome::refuse(&sentence),
            };
        }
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
                    let Some((expected, size)) = release_totals(confirmed.iter().copied()) else {
                        return Outcome::refuse(&words::free_up_space_failed(EN));
                    };
                    match acknowledge_released(e.door, &confirmed) {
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
        if release_totals(&items).is_none() {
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
            wire::shell_effect::Kind::PhotoDelete(wire::ShellPhotoDelete { items: requests }),
        )
    }
}

/// DELETE, ASKED ONCE (#1219): a photograph the camera roll holds is deleted from Centraid and the
/// phone, behind the phone's own confirmation, or removed from Centraid only. The vault is the
/// photograph's backup, so removing here never deletes the phone's copy unless the member says so.
struct DeleteChoice {
    ids: Vec<String>,
    offered: Vec<wire::Releasable>,
    pending: Option<Vec<wire::Releasable>>,
}

impl RoomScreen for DeleteChoice {
    fn key(&self) -> String {
        format!("{DELETE_CHOICE}{}", self.ids.join(","))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let count = self.ids.len() as u64;
        let originals = originals_of(b.door, &self.ids);
        let title = match originals.as_deref() {
            Ok(photos) if photos.iter().all(|photo| photo.is_video) => {
                words::delete_phone_videos(EN, count)
            }
            Ok(photos) if photos.iter().all(|photo| !photo.is_video) => {
                words::delete_phone_title(EN, count)
            }
            _ => words::delete_phone_items(EN, count),
        };
        self.offered = match &originals {
            Ok(photos) if b.door.photo_delete_supported() => library_items_of(b.door, photos),
            _ => Vec::new(),
        };
        let warning = match originals {
            Ok(photos) => match unbacked_photos(b.door, &photos) {
                0 => String::new(),
                1 if photos.len() == 1 && photos[0].is_video => words::unbacked_up_trash_video(EN),
                1 if photos.len() == 1 => words::unbacked_up_trash_one(EN),
                n => words::unbacked_up_trash_many(EN, n as u64),
            },
            Err(_) => words::unbacked_up_trash_many(EN, count),
        };
        let body = if self.offered.is_empty() {
            words::delete_phone_changed(EN)
        } else {
            words::delete_phone_body(EN, self.offered.len() as u64)
        };
        let mut content = vec![blocks::hero(&title).line(&body).block()];
        if !warning.is_empty() {
            content.push(blocks::prose(&warning));
        }
        let mut both = blocks::destructive(
            &mut b.sel,
            "delete/both",
            &words::delete_phone_both(EN),
            "Trash",
            Handler::Tag("both".to_owned()),
        );
        both.enabled = !self.offered.is_empty() && self.pending.is_none();
        content.push(blocks::action_stack(vec![
            both,
            blocks::action(
                &mut b.sel,
                "delete/only",
                &words::delete_phone_only(EN),
                "",
                Handler::Tag("only".to_owned()),
            ),
            blocks::action(
                &mut b.sel,
                "delete/cancel",
                &shared::kit_cancel(EN),
                "",
                Handler::Back,
            ),
        ]));
        room(wire::RoomKind::Sheet, &self.key())
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let trash = |e: &mut Event<'_>, ids: &[String]| match e
            .door
            .act(&Act::new("entity.trash", json!({ "ids": ids })))
        {
            Ok(done) => {
                let mut out = Outcome::done(&done.sentence, done.undo);
                out.nav = super::screen::Nav::Pop;
                out
            }
            Err(refused) => Outcome::refuse(&refused.0),
        };
        match tag {
            "only" | "both" if self.pending.is_some() => Outcome::default(),
            "only" => trash(e, &self.ids),
            "both" => {
                if !e.door.photo_delete_supported() {
                    return Outcome::refuse(&words::delete_phone_failed(EN));
                }
                let Ok(photos) = originals_of(e.door, &self.ids) else {
                    return Outcome::refuse(&words::delete_phone_failed(EN));
                };
                let items = library_items_of(e.door, &photos);
                if items.is_empty() || items != self.offered {
                    return Outcome::refuse(&words::delete_phone_changed(EN));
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
                    "photos:delete-from-phone",
                    wire::shell_effect::Kind::PhotoDelete(wire::ShellPhotoDelete {
                        items: requests,
                    }),
                )
            }
            "photos:delete-from-phone" => {
                let Input::Effect(result) = input else {
                    return Outcome::default();
                };
                let Some(items) = self.pending.take() else {
                    return Outcome::default();
                };
                match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled =>
                    {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::PhotoDeleted(deleted)) => {
                        let Some(confirmed) = confirmed_deleted_items(&items, &deleted.os_refs)
                        else {
                            return Outcome::refuse(&words::delete_phone_failed(EN));
                        };
                        if confirmed.len() != items.len() {
                            return Outcome::refuse(&words::delete_phone_failed(EN));
                        }
                        if e.door
                            .act(&Act::new("photo.mark_gone", json!({ "ids": self.ids })))
                            .is_err()
                        {
                            return Outcome::refuse(&words::delete_phone_failed(EN));
                        }
                        match e
                            .door
                            .act(&Act::new("entity.trash", json!({ "ids": self.ids })))
                        {
                            Ok(done) => {
                                let sentence = fill(
                                    &words::delete_phone_done(EN, self.ids.len() as u64),
                                    &[("moved", &done.sentence)],
                                );
                                let mut out = Outcome::done(&sentence, done.undo);
                                out.nav = super::screen::Nav::Pop;
                                out
                            }
                            Err(refused) => Outcome::refuse(&refused.0),
                        }
                    }
                    _ => Outcome::refuse(&words::delete_phone_failed(EN)),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// "DELETED ON YOUR PHONE" (#1219): photographs whose camera-roll original the phone no longer
/// holds. Centraid still has them; the member decides, per photo or for all, to delete them here
/// too (the ordinary trash, with Undo) or keep them. A photo never backed up says only a preview
/// is left.
struct RollGoneReview;

impl RoomScreen for RollGoneReview {
    fn key(&self) -> String {
        ROLL_GONE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let rows = roll_gone_rows(b);
        let unheld: BTreeSet<_> = unconfirmed_hashes(
            b.door,
            rows.iter()
                .filter_map(|row| centraid_vault::blob::decode_hash(&row.blob)),
        )
        .into_iter()
        .collect();
        let mut content = Vec::new();
        if rows.is_empty() {
            content.push(blocks::prose(&words::roll_gone_empty(EN)));
        } else {
            content.push(blocks::prose(&words::roll_gone_body(EN)));
            let items: Vec<wire::RoomBlock> = rows
                .iter()
                .map(|photo| {
                    let menu = blocks::menu(
                        &format!("roll/{}/menu", photo.id),
                        vec![blocks::menu_section(
                            "",
                            vec![
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("roll/{}/delete", photo.id),
                                    &words::roll_gone_delete(EN),
                                    Handler::Tag(format!("roll:delete:{}", photo.id)),
                                ),
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("roll/{}/keep", photo.id),
                                    &words::roll_gone_keep(EN),
                                    Handler::Tag(format!("roll:keep:{}", photo.id)),
                                ),
                            ],
                        )],
                        &mut b.sel,
                    );
                    let mut row = blocks::row(
                        &mut b.sel,
                        &format!("roll/{}", photo.id),
                        &photo.title,
                        Handler::Open(format!("photos/photo/{}", photo.id)),
                    )
                    .mark(blocks::thumb_mark(&photo.id, &photo.title, "photos"))
                    .menu_key(menu);
                    if centraid_vault::blob::decode_hash(&photo.blob)
                        .is_none_or(|hash| unheld.contains(hash.as_slice()))
                    {
                        row = row.meta(&words::roll_gone_preview(EN));
                    }
                    row.into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/roll-gone", "")
                    .blocks(items)
                    .into_block(),
            );
            content.push(blocks::action_stack(vec![
                blocks::destructive(
                    &mut b.sel,
                    "roll/delete-all",
                    &words::roll_gone_delete(EN),
                    "Trash",
                    Handler::Tag("roll:delete:*".to_owned()),
                ),
                blocks::action(
                    &mut b.sel,
                    "roll/keep-all",
                    &words::roll_gone_keep(EN),
                    "",
                    Handler::Tag("roll:keep:*".to_owned()),
                ),
            ]));
        }
        room(wire::RoomKind::PushedPage, ROLL_GONE)
            .title(&words::roll_gone_entry(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        let (delete, rest) = if let Some(rest) = tag.strip_prefix("roll:delete:") {
            (true, rest)
        } else if let Some(rest) = tag.strip_prefix("roll:keep:") {
            (false, rest)
        } else {
            return Outcome::default();
        };
        let ids: Vec<String> = if rest == "*" {
            let Ok(answer) = e
                .door
                .reader()
                .map_err(|_| ())
                .and_then(|reader| reader.run(&reads::ROLL_GONE, &Args::new()).map_err(|_| ()))
            else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            answer.rows.into_iter().map(|row| row.id).collect()
        } else {
            vec![rest.to_owned()]
        };
        if ids.is_empty() {
            return Outcome::default();
        }
        if delete {
            match e.door.act(&Act::new("entity.trash", json!({ "ids": ids }))) {
                Ok(done) => Outcome::done(&done.sentence, done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            }
        } else {
            match e
                .door
                .act(&Act::new("photo.keep_here", json!({ "ids": ids })))
            {
                Ok(done) => Outcome::done(&words::roll_gone_kept(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            }
        }
    }
}

fn days_left(door: &dyn super::door::Door, purge_at: &str) -> u64 {
    let local = door
        .wall_time(purge_at)
        .unwrap_or_else(|| purge_at.to_owned());
    let until = local.get(..10).and_then(civil::epoch_day_of);
    let today = civil::epoch_day_of(&door.today());
    until.zip(today).map_or(0, |(until, today)| {
        u64::try_from(until - today).unwrap_or(0)
    })
}

fn trash_label(row: &centraid_domain::apps::Trashed, title: &str) -> String {
    if row.is_video && !row.title.trim().is_empty() {
        format!("{title}. {}", words::kind_video(EN))
    } else {
        title.to_owned()
    }
}

/// A trashed photo or video in the Trash grid, with the days it has left.
pub(super) fn trash_tile(
    b: &mut Build<'_>,
    row: &centraid_domain::apps::Trashed,
    title: &str,
) -> wire::RoomPhotoTile {
    let left = days_left(b.door, &row.purge_at);
    let erases = super::said::trash_line(EN, b.door, &row.purge_at);
    let label = trash_label(row, title);
    wire::RoomPhotoTile {
        selector_id: b.sel.on(
            format!("trash/{}", row.id),
            Handler::Open(format!("{TRASH}/open/{}", row.id)),
        ),
        kind: if row.is_video {
            wire::RoomPhotoTileKind::Video
        } else {
            wire::RoomPhotoTileKind::Photo
        } as i32,
        thumb: Some(wire::RoomThumb {
            r#ref: row.id.clone(),
            alt: label.clone(),
            ..Default::default()
        }),
        badge: fill(&shared::days_count(EN, left), &[("n", &left.to_string())]),
        a11y_label: format!("{label}. {erases}"),
        ..Default::default()
    }
}

#[must_use]
pub(super) fn trash_grid(tiles: Vec<wire::RoomPhotoTile>) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        zoom: wire::RoomPhotoZoom::All as i32,
        sections: vec![wire::RoomPhotoSection {
            tiles,
            ..Default::default()
        }],
        in_page: true,
        ..Default::default()
    })
}

/// A read-only preview of a trashed photo or video.
pub(super) fn still(
    b: &mut Build<'_>,
    row: &centraid_domain::apps::Trashed,
    title: &str,
) -> wire::RoomBlock {
    blocks::media_block(blocks::media(
        &mut b.sel,
        "trash/photo",
        if row.is_video {
            wire::RoomMediaKind::Video
        } else {
            wire::RoomMediaKind::Image
        },
        wire::RoomThumb {
            r#ref: row.id.clone(),
            alt: trash_label(row, title),
            ..Default::default()
        },
        Handler::Tag("photo".to_owned()),
    ))
}

/// Said before a photo no backup device holds is deleted forever.
pub(super) fn purge_warning(b: &mut Build<'_>, id: &str) -> String {
    b.run(&reads::TRASHED_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map_or_else(
            || words::unbacked_up_warning_item(EN),
            |photo| unbacked_warning(b.door, &[photo.into()]),
        )
}

/// [`purge_warning`] for everything in the trash at once.
///
/// # Errors
/// The read's refusal.
pub(super) fn empty_trash_warning(b: &mut Build<'_>) -> Result<String, super::door::Refused> {
    let answer = b.pages(
        &reads::TRASH_PHOTOS,
        &Args::new(),
        EMPTY_TRASH_COUNTED,
        LastPage::Keep,
    )?;
    if answer.next.is_some() {
        return Ok(words::unbacked_up_empty_warning(EN));
    }
    let photos: Vec<_> = answer.rows.into_iter().map(Originals::from).collect();
    Ok(unbacked_warning(b.door, &photos))
}

#[cfg(test)]
mod window_tests {
    use super::*;

    #[test]
    fn every_jump_covers_the_requested_tile_and_keeps_rows_aligned() {
        let width = reads::LIBRARY_WINDOW.decl.bound;
        for total in [1, width, width + 1, 2_051, 4_151] {
            for target in 0..total {
                let start = window_start(u32::try_from(target).expect("test rank fits"), total);
                assert_eq!(start % 4, 0);
                assert!((start..start + width).contains(&target));
            }
            let end = window_start(u32::MAX, total);
            assert!((end..end + width).contains(&(total - 1)));
        }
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
        let result =
            Gallery::default().position(&mut build, &Scope::Library, "photo:current", false);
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
    fn free_space_counts_library_copies_even_when_their_bytes_match() {
        let items = [
            part("plain#still", 1),
            part("live#still", 1),
            part("live#motion", 2),
        ];
        assert_eq!(release_totals(&items), Some((3, 60)));
        let confirmed =
            confirmed_deleted_items(&items, &["plain#still".to_owned(), "live#still".to_owned()])
                .expect("both library copies were deleted");
        assert_eq!(release_totals(confirmed), Some((2, 40)));
        assert_eq!(release_totals([&items[0], &items[0]]), None);
        let mut too_big = part("large", 3);
        too_big.size = i64::MAX as u64;
        assert_eq!(release_totals([&items[0], &too_big]), None);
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

#[cfg(test)]
mod restoring_tests {
    use super::*;
    use std::sync::Mutex;

    struct RestoreDoor {
        answer: wire::RestoreStateResponse,
        asked: Mutex<Vec<Vec<Vec<u8>>>>,
    }

    impl Door for RestoreDoor {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _act: &Act) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("asking what a restore owes does not act")
        }

        fn undo(&self) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("asking what a restore owes does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn call(
            &self,
            request: &wire::Request,
        ) -> Result<wire::Response, super::super::door::Refused> {
            let Some(wire::request::Kind::RestoreState(asked)) = &request.kind else {
                unreachable!("only the restore state is asked");
            };
            self.asked
                .lock()
                .unwrap()
                .push(asked.content_hashes.clone());
            Ok(wire::Response {
                kind: Some(wire::response::Kind::RestoreState(self.answer.clone())),
            })
        }
    }

    fn door(progress: Option<wire::RestoreProgress>, not_back: Vec<Vec<u8>>) -> RestoreDoor {
        RestoreDoor {
            answer: wire::RestoreStateResponse {
                progress,
                not_back,
                absent: Vec::new(),
            },
            asked: Mutex::new(Vec::new()),
        }
    }

    fn photos() -> Vec<(String, String)> {
        vec![
            ("a".to_owned(), "11".repeat(32)),
            ("b".to_owned(), "22".repeat(32)),
            ("c".to_owned(), "11".repeat(32)),
            ("d".to_owned(), "not a hash".to_owned()),
        ]
    }

    fn originals(back: u64) -> Option<wire::RestoreProgress> {
        Some(wire::RestoreProgress {
            needs_space: false,
            previews_total: 1_282,
            previews_back: 1_282,
            originals_total: 1_282,
            originals_back: back,
        })
    }

    #[test]
    fn a_restore_names_its_count_and_every_photo_whose_original_is_owed() {
        let door = door(originals(410), vec![vec![0x11; 32]]);
        let photos = photos();
        let owed = restoring(
            &door,
            photos.iter().map(|(id, blob)| (id.as_str(), blob.as_str())),
        )
        .expect("a restore is under way");
        assert_eq!(owed.sentence, "Restoring files. 410 of 1,282 back.");
        assert_eq!(
            owed.coming.iter().map(String::as_str).collect::<Vec<_>>(),
            ["a", "c"],
            "both photos of the owed original, and not the one that is back"
        );
        assert_eq!(
            *door.asked.lock().unwrap(),
            vec![vec![vec![0x11; 32], vec![0x22; 32]]],
            "one ask, each original once"
        );

        let mut sections = vec![wire::RoomPhotoSection {
            tiles: ["a", "b"]
                .into_iter()
                .map(|id| wire::RoomPhotoTile {
                    thumb: Some(wire::RoomThumb {
                        r#ref: id.to_owned(),
                        ..Default::default()
                    }),
                    a11y_label: "Wed 4 Nov".to_owned(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }];
        mark_original_coming(&mut sections, &owed.coming);
        let tiles = &sections[0].tiles;
        assert!(tiles[0].original_coming && !tiles[1].original_coming);
        assert_eq!(tiles[0].a11y_label, "Wed 4 Nov. Original still coming back");
        assert_eq!(tiles[1].a11y_label, "Wed 4 Nov");
    }

    #[test]
    fn previews_are_said_first_and_nothing_is_said_once_everything_is_back() {
        let previews = door(
            Some(wire::RestoreProgress {
                needs_space: false,
                previews_total: 1_240,
                previews_back: 312,
                originals_total: 1_282,
                originals_back: 0,
            }),
            Vec::new(),
        );
        let owed = restoring(&previews, std::iter::empty()).expect("previews are owed");
        assert_eq!(owed.sentence, "Restoring previews. 312 of 1,240 back.");
        assert!(owed.coming.is_empty());

        let photos = photos();
        let each = |door: &RestoreDoor| {
            restoring(
                door,
                photos.iter().map(|(id, blob)| (id.as_str(), blob.as_str())),
            )
            .is_none()
        };
        assert!(each(&door(originals(1_282), Vec::new())), "all back");
        assert!(each(&door(None, Vec::new())), "no restore");
    }

    #[test]
    fn an_original_no_backup_has_is_never_said_to_be_coming() {
        let blob = "11".repeat(32);
        let mut gone = door(None, Vec::new());
        gone.answer.absent = vec![vec![0x11; 32]];
        assert_eq!(away(&gone, &blob), Some(Away::Absent), "with no restore");
        gone.answer.progress = originals(410);
        assert_eq!(away(&gone, &blob), Some(Away::Absent), "and during one");
        let owed = door(originals(410), vec![vec![0x11; 32]]);
        assert_eq!(away(&owed, &blob), Some(Away::Coming));
        assert_eq!(away(&door(None, Vec::new()), &blob), None);
        assert_eq!(away(&owed, "not a hash"), None);
    }
}
