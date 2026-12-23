mod camera;
mod editor;
mod info;
mod on_this_day;
mod when;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, photos as reads};
use centraid_domain::read::Args;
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
const SHELF_ARCHIVED: &str = "photos/shelf/archived";
pub const PLACES: &str = "photos/places";
const UNPLACED: &str = "photos/places/unplaced";
pub const NEW_ALBUM: &str = "photos/albums/new";
pub const NEW_PLACE: &str = "photos/places/new";
pub const TRASH: &str = "photos/trash";
const DELETE_CHOICE: &str = "photos/delete/";
const ALBUMS_FOR: &str = "photos/albums-for/";
const FREE_SPACE: &str = "photos/free-space";
const ROLL_GONE: &str = "photos/roll-gone";
const FREE_SPACE_BATCH: u64 = 100;
const EMPTY_TRASH_COUNTED: usize = 2_000;

const EN: Locale = Locale::En;

fn trashed_kind(b: &mut Build<'_>, id: &str) -> Result<Option<String>, super::door::Refused> {
    Ok(b.run(&reads::TRASH_KIND, &Args::new().text("id", id))?
        .rows
        .into_iter()
        .next())
}

const SLIDESHOW_INTERVAL_MS: u32 = 4_000;

#[derive(Debug, PartialEq, Eq)]
struct Position {
    previous: Option<String>,
    next: Option<String>,
    index: usize,
    count: usize,
    around: Vec<(usize, String)>,
    rank: Option<reads::LibraryRank>,
}

impl Position {
    fn target(&self, at: usize) -> Option<&str> {
        if at == 0 {
            return self.rank.as_ref().map(|r| r.first.as_str());
        }
        self.around
            .iter()
            .find(|(index, _)| *index == at)
            .map(|(_, id)| id.as_str())
    }

    fn lookup(&self, id: &str) -> Option<Args> {
        let rank = self.rank.as_ref()?;
        let index = if id == rank.first {
            0
        } else {
            self.around.iter().find(|(_, other)| other == id)?.0
        };
        Some(
            Args::new()
                .text("owner", &rank.owner)
                .text("first", &rank.first)
                .int("writes", rank.writes)
                .int("newer", i64::try_from(index).ok()?)
                .int(
                    "older",
                    i64::try_from(self.count.checked_sub(index + 1)?).ok()?,
                ),
        )
    }
}

// Replacing the viewer creates a new screen. Share only the most recent
// strip within this room registry, never across runtimes.
#[derive(Default, Clone)]
struct Gallery(Arc<Mutex<Option<Arc<Position>>>>);

impl Gallery {
    fn position(
        &self,
        b: &mut Build<'_>,
        id: &str,
        archived: bool,
    ) -> Result<Arc<Position>, super::door::Refused> {
        if archived {
            return Ok(Arc::new(Position {
                previous: None,
                next: None,
                index: 0,
                count: 1,
                around: Vec::new(),
                rank: None,
            }));
        }
        let args = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|p| p.lookup(id))
            .unwrap_or_else(|| {
                Args::new()
                    .text("owner", "")
                    .text("first", "")
                    .int("writes", -1)
                    .int("newer", 0)
                    .int("older", 0)
            });
        let mut rows = b.run(&reads::LIBRARY_STRIP, &args.text("id", id))?.rows;
        rows.sort_unstable_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        let failed = || super::door::Refused(shared::read_failed(EN));
        let at = rows
            .iter()
            .position(|row| row.rank.is_some())
            .ok_or_else(failed)?;
        let rank = rows[at].rank.take().ok_or_else(failed)?;
        let index = usize::try_from(rank.newer).map_err(|_| failed())?;
        let count = index
            .checked_add(usize::try_from(rank.older).map_err(|_| failed())?)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(failed)?;
        let start = index.checked_sub(at).ok_or_else(failed)?;
        if rows.len() > count - start {
            return Err(failed());
        }
        let position = Arc::new(Position {
            previous: at.checked_sub(1).map(|i| rows[i].id.clone()),
            next: rows.get(at + 1).map(|r| r.id.clone()),
            index,
            count,
            around: rows
                .into_iter()
                .enumerate()
                .map(|(i, row)| (start + i, row.id))
                .collect(),
            rank: Some(rank),
        });
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&position));
        Ok(position)
    }

    fn at(&self, door: &dyn Door, current: &str, index: u32) -> Result<String, String> {
        let cached = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let displayed = cached
            .as_ref()
            .filter(|p| p.target(p.index) == Some(current));
        if displayed.is_some_and(|p| index as usize >= p.count) {
            return Err(words::not_found(EN));
        }
        let hint = displayed.and_then(|p| Some((p.rank.as_ref()?, p.target(index as usize)?)));
        let args = if let Some((rank, id)) = hint {
            Args::new()
                .text("owner", &rank.owner)
                .int("writes", rank.writes)
                .text("candidate", id)
        } else {
            Args::new()
                .text("owner", "")
                .int("writes", -1)
                .text("candidate", "")
        };
        let Ok(reader) = door.reader() else {
            return Err(shared::read_failed(EN));
        };
        let Ok(answer) = reader.run(
            &reads::LIBRARY_JUMP,
            &args
                .text("current", current)
                .int("target", i64::from(index)),
        ) else {
            return Err(shared::read_failed(EN));
        };
        answer
            .rows
            .into_iter()
            .next()
            .flatten()
            .ok_or_else(|| words::not_found(EN))
    }
}

fn strip_items(position: &Position) -> Vec<wire::RoomPhotoStripItem> {
    if position.around.len() < 2 {
        return Vec::new();
    }
    position
        .around
        .iter()
        .map(|(at, id)| wire::RoomPhotoStripItem {
            thumb: Some(wire::RoomThumb {
                r#ref: id.clone(),
                alt: fill(
                    &words::photo_counter(EN),
                    &[
                        ("index", &(at + 1).to_string()),
                        ("count", &position.count.to_string()),
                    ],
                ),
                ..Default::default()
            }),
            index: u32::try_from(*at).unwrap_or(u32::MAX),
            current: *at == position.index,
        })
        .collect()
}

const VIEW_PREF_KEY: &str = "view.photos";
const MAX_NAME_CHARS: usize = 200;
const FILTER_STARRED: &str = "filter/starred";

#[must_use]
pub fn registry() -> Registry {
    let gallery = Gallery::default();
    Registry::new()
        .exact(PHOTOS, || Box::new(LibraryPage::default()))
        .exact(COLLECTIONS, || Box::new(Collections { loaded: 50 }))
        .exact(SHELF_STARRED, || Box::new(ShelfPage::new(Shelf::Starred)))
        .exact(SHELF_VIDEOS, || Box::new(ShelfPage::new(Shelf::Videos)))
        .exact(SHELF_ARCHIVED, || Box::new(ShelfPage::new(Shelf::Archived)))
        .exact(PLACES, || Box::new(PlacesList::default()))
        .exact(UNPLACED, || Box::new(ShelfPage::new(Shelf::Unplaced)))
        .exact(NEW_ALBUM, || Box::new(NewAlbumForm::default()))
        .exact(NEW_PLACE, || Box::new(NewPlaceForm::default()))
        .exact(TRASH, || Box::new(PhotosTrash::default()))
        .exact("photos/trash/empty", || Box::new(EmptyTrashConfirm))
        .exact(FREE_SPACE, || {
            Box::new(FreeSpaceReview {
                pending: None,
                albums_loaded: 50,
            })
        })
        .exact(ROLL_GONE, || Box::new(RollGoneReview))
        .with(Box::new(move |key| {
            if let Some(ids) = key.strip_prefix(DELETE_CHOICE) {
                return Some(Box::new(DeleteChoice {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    pending: None,
                }));
            }
            if let Some(ids) = key.strip_prefix(ALBUMS_FOR) {
                return Some(Box::new(PickAlbumForPhoto {
                    ids: ids.split(',').map(str::to_owned).collect(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix(OPEN_TRASHED) {
                let (id, purge_at) = rest.split_once('/')?;
                return Some(Box::new(TrashedOpen {
                    id: id.to_owned(),
                    purge_at: purge_at.to_owned(),
                }));
            }
            if let Some(id) = key.strip_prefix("photos/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(day) = key.strip_prefix(on_this_day::ROUTE) {
                return on_this_day::DayPage::of(day)
                    .map(|page| Box::new(page) as Box<dyn RoomScreen>);
            }
            if let Some(id) = key.strip_prefix("photos/slideshow/") {
                return Some(Box::new(SlideshowStage {
                    id: id.to_owned(),
                    gallery: gallery.clone(),
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/photo/") {
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(editor::PhotoEditor::new(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/when") {
                    return Some(Box::new(when::AdjustWhen::new(id.to_owned())));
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
                        expected_rev: None,
                    }));
                }
                return Some(Box::new(PhotoViewer {
                    gallery: gallery.clone(),
                    id: rest.to_owned(),
                    details_open: false,
                    original_error: None,
                }));
            }
            if let Some(rest) = key.strip_prefix("photos/album/") {
                if let Some(id) = rest.strip_suffix("/add") {
                    return Some(Box::new(AddPhotosToAlbum {
                        album_id: id.to_owned(),
                        loaded: 50,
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
    let answer = match door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::RestoreState(
                wire::RestoreStateRequest {
                    content_hashes: owners.keys().map(|hash| hash.to_vec()).collect(),
                },
            )),
        })
        .ok()?
        .kind
    {
        Some(wire::response::Kind::RestoreState(answer)) => answer,
        _ => return None,
    };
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
    still: String,
    motion: Option<String>,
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

fn acknowledge_released(door: &dyn Door, items: &[wire::Releasable]) -> Result<u32, String> {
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

/// `November 2026` out of a `YYYY-MM-…` stamp, or the stamp when it holds no month.
fn month_title(stamp: &str) -> String {
    let month = civil::month_of(EN, stamp);
    match stamp.get(..4) {
        Some(year) if !month.is_empty() => format!("{month} {year}"),
        _ => stamp.to_owned(),
    }
}

fn build_photo_sections(
    sel: &mut Sel,
    rows: &[reads::PhotoTile],
    zoom: wire::RoomPhotoZoom,
    newest_last: bool,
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
                ..Default::default()
            }),
            duration_label: format_duration(tile.duration_s),
            starred: tile.starred,
            selected: is_picked(id),
            a11y_label: label,
            existing: false,
            original_coming: false,
            badge: String::new(),
        });
    }
    let mut sections: Vec<wire::RoomPhotoSection> = grouped
        .into_iter()
        .map(|(key, mut tiles)| {
            if newest_last {
                tiles.reverse();
            }
            match zoom {
                wire::RoomPhotoZoom::Years => wire::RoomPhotoSection {
                    date: key.clone(),
                    heading: key,
                    tiles,
                    note: false,
                },
                wire::RoomPhotoZoom::Months => wire::RoomPhotoSection {
                    date: month_title(&key),
                    heading: month_title(&key),
                    tiles,
                    note: false,
                },
                _ => wire::RoomPhotoSection {
                    date: month_title(key.get(..7).unwrap_or(&key)),
                    heading: String::new(),
                    tiles,
                    note: false,
                },
            }
        })
        .collect();
    if !newest_last {
        sections.reverse();
    }
    sections
}

/// A grid of photos known by id and name alone.
pub(super) fn plain_grid(
    b: &mut Build<'_>,
    photos: &[(String, String)],
    next_page_selector_id: String,
) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        sections: vec![wire::RoomPhotoSection {
            tiles: plain_tiles(b, photos),
            ..Default::default()
        }],
        next_page_selector_id,
        ..Default::default()
    })
}

/// One line of a few photos inside a page of other things.
pub(super) fn strip(b: &mut Build<'_>, photos: &[(String, String)]) -> wire::RoomBlock {
    blocks::photo_grid(wire::RoomPhotoGrid {
        zoom: wire::RoomPhotoZoom::Months as i32,
        sections: vec![wire::RoomPhotoSection {
            tiles: plain_tiles(b, photos),
            ..Default::default()
        }],
        in_page: true,
        ..Default::default()
    })
}

fn plain_tiles(b: &mut Build<'_>, photos: &[(String, String)]) -> Vec<wire::RoomPhotoTile> {
    photos
        .iter()
        .map(|(id, title)| wire::RoomPhotoTile {
            selector_id: b.sel.on(
                format!("tile/{id}"),
                Handler::Open(format!("photos/photo/{id}")),
            ),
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

/// One grid tile for a photo read by id.
fn detail_tile(
    sel: &mut Sel,
    photo: &reads::PhotoDetail,
    handler: Handler,
    selected: bool,
) -> wire::RoomPhotoTile {
    let label = if photo.title.is_empty() {
        civil::long_day(
            EN,
            short_day(photo.taken_at.as_deref().unwrap_or(&photo.created_at)),
        )
    } else {
        photo.title.clone()
    };
    wire::RoomPhotoTile {
        selector_id: sel.on(format!("tile/{}", photo.id), handler),
        kind: tile_kind(&photo.form) as i32,
        thumb: Some(wire::RoomThumb {
            r#ref: photo.id.clone(),
            alt: label.clone(),
            ..Default::default()
        }),
        duration_label: format_duration(photo.duration_s),
        starred: photo.starred,
        selected,
        a11y_label: label,
        existing: false,
        original_coming: false,
        badge: String::new(),
    }
}

/// Why a photo is a result when its picture and its name do not say so: the album, tag or live note
/// that carries the searched word. A photograph whose own words matched has no reason and stays a
/// tile.
fn match_reason(b: &mut Build<'_>, hit: &centraid_search::Target, term: &str) -> Option<String> {
    let needle = term.to_lowercase();
    let says = |text: &str| text.to_lowercase().contains(&needle);
    if says(&hit.title) {
        return None;
    }
    let id = Args::new().text("id", &hit.id);
    let albums = b.all(&reads::PHOTO_ALBUMS, &id);
    let tags = b
        .run(&centraid_domain::apps::notes::NOTE_TAGS, &id)
        .map(|answer| answer.rows);
    let notes = b.run(&reads::NOTES_ABOUT, &id).map(|answer| answer.rows);
    let album = albums
        .iter()
        .flatten()
        .find(|album| says(&album.title))
        .map(|album| album.title.as_str());
    let tag = tags
        .iter()
        .flatten()
        .find(|tag| says(&tag.title))
        .map(|tag| tag.title.as_str());
    let note = notes
        .iter()
        .flatten()
        .find(|note| says(&note.title) || says(&note.body));
    let snippet = hit.snippet.to_lowercase();
    let label_matched = |title: &str| says(title) && snippet.contains(&title.to_lowercase());
    let by_label = album.is_some_and(label_matched)
        || tag.is_some_and(label_matched)
        || note.is_some_and(|note| label_matched(&note.title));
    if says(&hit.snippet) && !by_label {
        return None;
    }
    if let Some(title) = album {
        return Some(fill(&words::search_in_album(EN), &[("title", title)]));
    }
    if let Some(title) = tag {
        return Some(fill(&words::search_tagged(EN), &[("title", title)]));
    }
    let note = note?;
    let text = excerpt(&note.body, &needle).unwrap_or_else(|| note.title.clone());
    Some(fill(&words::search_note(EN), &[("text", &text)]))
}

/// The words around the first match of `needle` in `body`, cut at word edges and marked with an
/// ellipsis where the body goes on.
fn excerpt(body: &str, needle: &str) -> Option<String> {
    const AROUND: usize = 18;
    let chars: Vec<char> = body.chars().collect();
    let lowered: Vec<char> = body.to_lowercase().chars().collect();
    let wanted: Vec<char> = needle.chars().collect();
    if lowered.len() != chars.len() || wanted.is_empty() {
        return None;
    }
    let at = (0..=lowered.len().checked_sub(wanted.len())?)
        .find(|&at| lowered[at..at + wanted.len()] == wanted[..])?;
    let mut start = at.saturating_sub(AROUND);
    let mut end = (at + wanted.len() + AROUND).min(chars.len());
    while start > 0 && start < at && !chars[start - 1].is_whitespace() {
        start += 1;
    }
    while end < chars.len() && end > at + wanted.len() && !chars[end].is_whitespace() {
        end -= 1;
    }
    let words: String = chars[start..end].iter().collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!(
        "{}{words}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" },
    ))
}

/// The matched word in a reason line, bold: every case-insensitive occurrence of `term`, in UTF-16
/// units as the wire counts them.
fn reason_highlights(reason: &str, term: &str) -> Vec<wire::RoomHighlight> {
    let needle: Vec<u16> = term.to_lowercase().encode_utf16().collect();
    let hay: Vec<u16> = reason.to_lowercase().encode_utf16().collect();
    if needle.is_empty() || hay.len() != reason.encode_utf16().count() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = 0;
    while at + needle.len() <= hay.len() {
        if hay[at..at + needle.len()] == needle[..] {
            found.push(wire::RoomHighlight {
                start: u32::try_from(at).unwrap_or(u32::MAX),
                length: u32::try_from(needle.len()).unwrap_or(u32::MAX),
            });
            at += needle.len();
        } else {
            at += 1;
        }
    }
    found
}

const SEARCHED: &[&str] = &["photo", "album", "place"];

fn search_content(b: &mut Build<'_>, term: &str, selecting: bool) -> Vec<wire::RoomBlock> {
    let hits: Vec<_> = b.ui.search_hits().to_vec();
    let mut tiles = Vec::new();
    let mut rows = Vec::new();
    for hit in &hits {
        let reason = (hit.entity == "photo" && !hit.in_earlier_version && !selecting)
            .then(|| match_reason(b, hit, term))
            .flatten();
        if let Some(reason) = reason {
            let mut row = search_view::plain_row(
                &mut b.sel,
                hit,
                &format!("search/hit/{}", hit.id),
                Handler::OpenSearchResult(format!("photos/photo/{}", hit.id)),
            );
            let highlights = reason_highlights(&reason, term);
            search_view::reasoned(&mut row, "", &reason, highlights);
            rows.push(blocks::block(wire::room_block::Kind::Row(Box::new(row))));
            continue;
        }
        if hit.entity == "photo" && !hit.in_earlier_version {
            let Ok(answer) = b.run(&reads::BY_ID, &Args::new().text("id", &hit.id)) else {
                continue;
            };
            let Some(photo) = answer.rows.into_iter().next() else {
                continue;
            };
            let handler = if selecting {
                Handler::Pick(photo.id.clone())
            } else {
                Handler::OpenSearchResult(format!("photos/photo/{}", photo.id))
            };
            let picked = selecting && b.ui.is_picked(&photo.id);
            tiles.push(detail_tile(&mut b.sel, &photo, handler, picked));
            continue;
        }
        let route = if hit.in_earlier_version {
            super::home::route_for_versions(&hit.entity, &hit.id)
        } else {
            super::home::route_for_entity(&hit.entity, &hit.id)
        };
        if !search_view::is_container(&hit.entity) {
            let mut row = search_view::plain_row(
                &mut b.sel,
                hit,
                &format!("search/hit/{}", hit.id),
                Handler::OpenSearchResult(route),
            );
            if hit.entity == "photo" && hit.in_earlier_version {
                row.meta = shared::search_in_earlier_version(EN);
            }
            rows.push(blocks::block(wire::room_block::Kind::Row(Box::new(row))));
        }
    }
    let has_more = b.ui.search_next().is_some();
    let mut content = Vec::new();
    if !tiles.is_empty() {
        let next_page_selector_id = if has_more && rows.is_empty() {
            b.sel.next_page("search/more", "search/section/photo")
        } else {
            String::new()
        };
        content.push(blocks::photo_grid(wire::RoomPhotoGrid {
            zoom: wire::RoomPhotoZoom::Unspecified as i32,
            sections: vec![wire::RoomPhotoSection {
                heading: fill(&words::search_matched(EN), &[("term", term)]),
                tiles,
                note: true,
                ..Default::default()
            }],
            next_page_selector_id,
            viewer: None,
            ..Default::default()
        }));
    }
    if !rows.is_empty() {
        let mut section = blocks::section(&mut b.sel, "search/section/rows", "").blocks(rows);
        if has_more {
            section = section.next_page(&mut b.sel, "search/more");
        }
        content.push(section.into_block());
    }
    if content.is_empty() && has_more {
        content.push(
            blocks::section(&mut b.sel, "search/section/containers", "")
                .next_page(&mut b.sel, "search/more")
                .into_block(),
        );
    }
    content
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

/// The last section of Collections, holding what other apps keep in More, in More's order: the
/// camera roll's row, the app's own rows, Export and Trash.
fn utilities(b: &mut Build<'_>) -> wire::RoomBlock {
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
            mark: Some(blocks::glyph_mark(key, "slate")),
            chevron: true,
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
            .mark(blocks::glyph_mark("Smartphone", "slate"))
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
            .mark(blocks::glyph_mark("Archive", "slate"))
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
        .mark(blocks::glyph_mark("Upload", "slate"))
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
        .mark(blocks::glyph_mark("Trash", "slate"))
        .chevron()
        .into_block(),
    );
    blocks::section(sel, "section/utilities", &words::section_utilities(EN))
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
            "selection/album",
            &words::menu_add_to_album(EN),
            Handler::Open(format!("{ALBUMS_FOR}{}", ids.join(","))),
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
        blocks::menu_item(
            sel,
            "selection/unstar",
            &words::menu_unstar(EN),
            Handler::Act(Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": ids }),
            )),
        ),
        trash,
    ]
}

/// The most photos a drag of the scroll indicator loads at once; past it the grid pages as it scrolls.
const JUMP_MAX_TILES: usize = 2_000;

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

/// How many photos the whole Library holds: every row when it is all loaded, else one count.
fn library_total(b: &mut Build<'_>, loaded: usize, complete: bool) -> Option<u32> {
    if complete {
        return u32::try_from(loaded).ok();
    }
    let answer = b
        .run(
            &reads::TAKEN_COUNT,
            &Args::new().int("from", i64::MIN).int("to", i64::MAX),
        )
        .ok()?;
    answer
        .rows
        .first()
        .map(|row| u32::try_from(row.count.max(0)).unwrap_or(u32::MAX))
}

impl RoomScreen for LibraryPage {
    fn key(&self) -> String {
        PHOTOS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let zoom = *self.zoom.get_or_insert_with(|| load_zoom(b.door));
        let only_starred = b.ui.is_filtered(FILTER_STARRED);
        let term = b.ui.search_term().trim().to_owned();

        let answer = if only_starred {
            b.pages(&reads::STARRED, &Args::new(), self.loaded, LastPage::Keep)
        } else {
            b.pages(
                &reads::LIBRARY_GRID,
                &Args::new(),
                self.loaded,
                LastPage::Keep,
            )
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::AppPlace, PHOTOS)
                    .title(&words::title(EN))
                    .band(photos_band(b, PHOTOS))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let rows = answer.rows;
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

        let ids: Vec<String> = if term.is_empty() {
            rows.iter().map(|r| r.id.clone()).collect()
        } else {
            b.ui.search_hits().iter().map(|r| r.id.clone()).collect()
        };
        b.ui.list(ids);

        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();

        let mut f_all = blocks::menu_item(
            &mut b.sel,
            "filter/all",
            &words::filter_all_photos(EN),
            Handler::FilterClear,
        );
        f_all.checked = !only_starred;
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
                vec![f_all, f_starred],
            )],
            &mut b.sel,
        );

        let mut content = Vec::new();
        let mut total = 0_u32;
        let mut restore_line = None;
        if !term.is_empty() {
            content = search_content(b, &term, selecting);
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
                    "",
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
                        tail: first::Tail::None,
                        refused,
                    },
                ));
            }
        } else {
            let grouped_by = if selecting {
                wire::RoomPhotoZoom::All
            } else {
                zoom
            };
            let mut sections =
                build_photo_sections(&mut b.sel, &rows, grouped_by, true, selecting, |id| {
                    b.ui.is_picked(id)
                });
            if let Some(restoring) = restoring(
                b.door,
                rows.iter().map(|row| (row.id.as_str(), row.blob.as_str())),
            ) {
                mark_original_coming(&mut sections, &restoring.coming);
                restore_line = Some(restoring.sentence);
            }
            let next_page = if answer.next.is_some() {
                b.sel.next_page("grid/more", "grid")
            } else {
                String::new()
            };
            blocks::canvas(&mut b.sel, "photo-grid-zoom", "zoom");
            blocks::canvas(&mut b.sel, "photo-grid-run", "run");
            blocks::canvas(&mut b.sel, "photo-grid-scrub", "scrub");
            // Picking is done at full size, and the Years/Months/All pill would sit over the
            // selection bar: a grid without a zoom draws as All and carries no pill.
            let shown_zoom = if selecting {
                wire::RoomPhotoZoom::Unspecified
            } else {
                zoom
            };
            let browsing = !selecting && !only_starred;
            let complete = answer.next.is_none();
            if complete || browsing {
                total = library_total(b, rows.len(), complete).unwrap_or(0);
            }
            let scrubber = if browsing && total > 1 {
                Some(wire::RoomPhotoScrubber {
                    total,
                    a11y_label: words::scrub_a11y(EN),
                })
            } else {
                None
            };
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: shown_zoom as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
                scrubber,
                selecting,
                library: true,
                in_page: false,
                ..Default::default()
            }));
        }

        let count_line = if let Some(sentence) = restore_line.filter(|_| !selecting) {
            sentence
        } else if total > 0 && !selecting {
            words::photos_count(EN, u64::from(total))
        } else if rows.is_empty()
            && term.is_empty()
            && !only_starred
            && first::refused(b.door, "photos")
        {
            words::photos_count(EN, 0)
        } else {
            String::new()
        };
        let mut sel_actions = selection_actions(&mut b.sel, &picked);
        let trash_item = sel_actions.pop().unwrap_or_default();
        let more_items = sel_actions;
        let sel_label = words::selected_count(EN, picked.len() as u64);
        let band = photos_band(b, PHOTOS);

        let mut frame = room(wire::RoomKind::AppPlace, PHOTOS);
        frame = if term.is_empty() {
            frame
                .title(&words::title(EN))
                .subtitle(&count_line)
                .filter(&mut b.sel, filter_menu, Vec::new(), b.ui)
                .key(
                    &mut b.sel,
                    "header/select",
                    wire::RoomKeyRole::Verb,
                    "",
                    &shared::menu_select(EN),
                    Handler::SelectMode(true),
                )
        } else {
            frame.title(&words::search_title(EN))
        };
        let mut built = frame
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &sel_label, Vec::new())
            .ready(content)
            .build();
        if let Some(selection) = built.selection.as_mut()
            && selection.on
        {
            let picked_any = !picked.is_empty();
            let mut send = blocks::menu_item(
                &mut b.sel,
                "selection/send",
                &words::selection_send_copies(EN),
                Handler::Tag("selection/send".to_owned()),
            );
            send.icon = "Share".to_owned();
            send.enabled = picked_any;
            let mut trash = trash_item;
            trash.icon = "Trash".to_owned();
            trash.enabled = picked_any;
            if let Some(section) = selection
                .more
                .as_mut()
                .and_then(|more| more.sections.first_mut())
            {
                section.items.extend(more_items);
            }
            if !picked_any {
                selection.label = words::selection_none(EN);
            }
            selection.actions = vec![send, trash];
            selection.icon_bar = true;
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
        if let Some(out) = handle_nav(e, tag) {
            return out;
        }
        if tag == "selection/trash" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            let outcome = delete_entry(e, &ids, false);
            if outcome.status.as_ref().is_none_or(|status| !status.refused) {
                e.ui.select_mode(false);
            }
            return outcome;
        }
        if tag == "selection/send" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            return send_copies(e, &ids);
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
        if let Input::Canvas(wire::room_canvas_event::Kind::PhotoRun(run)) = input {
            let full = run
                .photo_ids
                .iter()
                .fold(false, |full, id| e.ui.set_picked(id, run.picked) || full);
            return if full {
                Outcome::refuse(&shared::selection_limit(EN))
            } else {
                Outcome::default()
            };
        }
        if let Input::Canvas(wire::room_canvas_event::Kind::PhotoScrub(scrubbed)) = input {
            let through = (scrubbed.position as usize).saturating_add(50);
            self.loaded = self.loaded.max(through.min(JUMP_MAX_TILES));
            return Outcome::default();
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

/// A photo's moment where it was taken: `stamp` is local `YYYY-MM-DDTHH:MM`, from the file's own
/// UTC offset when it gave one, else this phone's zone.
struct CaptureLocal {
    stamp: String,
}

fn capture_local(door: &dyn Door, photo: &reads::PhotoDetail) -> CaptureLocal {
    let raw = photo.taken_at.as_deref().unwrap_or(&photo.created_at);
    if let (Some(offset), Some(ms)) = (
        photo.offset_min,
        centraid_vault::time::recurrence::parse_instant_ms(raw),
    ) {
        let local = ms + offset * 60_000;
        let minute = local.rem_euclid(86_400_000) / 60_000;
        return CaptureLocal {
            stamp: format!(
                "{}T{:02}:{:02}",
                civil::civil_day_of(local.div_euclid(86_400_000)),
                minute / 60,
                minute % 60
            ),
        };
    }
    CaptureLocal {
        stamp: door.wall_time(raw).unwrap_or_else(|| raw.to_owned()),
    }
}

/// The one place a photo's coordinates are printed, behind the member's own tap.
fn exact_location(lat: Option<f64>, lon: Option<f64>) -> Option<String> {
    let (lat, lon) = (lat?, lon?);
    (lat.is_finite() && lon.is_finite()).then(|| format!("{lat:.5}, {lon:.5}"))
}

/// What one send carries, a photo or a selection of them: 500 MB of originals.
const SEND_COPY_MAX_BYTES: u64 = 500_000_000;

fn copy_name(photo: &reads::PhotoDetail) -> String {
    let stem = if photo.title.trim().is_empty() {
        words::kind_photo(EN)
    } else {
        photo.title.trim().to_owned()
    };
    format!("{stem}.{}", format_name(&photo.media_type).to_lowercase())
}

/// Send copies: a selection's files as this phone holds them, handed to the system share sheet
/// together, unless they add up to more than one send carries.
fn send_copies(e: &mut Event<'_>, ids: &[String]) -> Outcome {
    if ids.is_empty() {
        return Outcome::default();
    }
    let reader = match e.door.reader() {
        Ok(reader) => reader,
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let mut photos = Vec::with_capacity(ids.len());
    let mut total = 0_u64;
    for id in ids {
        let photo = match reader.run(&reads::BY_ID, &Args::new().text("id", id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
        };
        let Some(photo) = photo else {
            return Outcome::refuse(&words::not_found(EN));
        };
        total = total.saturating_add(u64::try_from(photo.size).unwrap_or(0));
        photos.push(photo);
    }
    if total > SEND_COPY_MAX_BYTES {
        let size = format_bytes(i64::try_from(SEND_COPY_MAX_BYTES).unwrap_or(i64::MAX));
        return Outcome::refuse(&fill(&words::send_copies_too_big(EN), &[("size", &size)]));
    }
    let mut items = Vec::with_capacity(photos.len());
    let mut names = BTreeSet::new();
    for photo in &photos {
        let Ok(bytes) = e.door.held_bytes(&photo.blob, SEND_COPY_MAX_BYTES) else {
            return Outcome::refuse(&shared::original_unavailable(EN));
        };
        let Ok(path) = e.door.stage_export(&bytes) else {
            return Outcome::refuse(&shared::export_prepare_failed(EN));
        };
        let mut name = copy_name(photo);
        if !names.insert(name.clone()) {
            name = format!("{} {name}", items.len() + 1);
            names.insert(name.clone());
        }
        items.push(wire::ShellShareItem {
            name,
            media_type: photo.media_type.clone(),
            text: String::new(),
            path,
        });
    }
    super::export::share_files(items, &words::selection_send_copies(EN))
}

/// Send a copy: the photo's file as this phone holds it, handed to the system share sheet.
fn send_copy(e: &mut Event<'_>, id: &str) -> Outcome {
    let reader = match e.door.reader() {
        Ok(reader) => reader,
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let photo = match reader.run(&reads::BY_ID, &Args::new().text("id", id)) {
        Ok(answer) => answer.rows.into_iter().next(),
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let Some(photo) = photo else {
        return Outcome::refuse(&words::not_found(EN));
    };
    let Ok(bytes) = e.door.held_bytes(&photo.blob, SEND_COPY_MAX_BYTES) else {
        return Outcome::refuse(&shared::original_unavailable(EN));
    };
    let Ok(path) = e.door.stage_export(&bytes) else {
        return Outcome::refuse(&shared::export_prepare_failed(EN));
    };
    super::export::share_file(
        &copy_name(&photo),
        &photo.media_type,
        &path,
        &words::verb_send_copy(EN),
    )
}

struct PhotoViewer {
    gallery: Gallery,
    id: String,
    details_open: bool,
    original_error: Option<String>,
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

        let position = match self.gallery.position(b, &photo.id, photo.archived) {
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
            if let Ok(att) = b.run(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            ) {
                let items: Vec<_> = att
                    .rows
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
        let star_label = if photo.starred {
            words::menu_unstar(EN)
        } else {
            words::menu_star(EN)
        };
        let mut menu_items = vec![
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
            blocks::menu_item(
                &mut b.sel,
                "viewer/menu/organize",
                &shared::organize(EN),
                Handler::Open(super::organize::route(std::slice::from_ref(&self.id))),
            ),
            super::link_picker::menu_item(&mut b.sel, "viewer/menu", &self.id),
        ];
        if photo.form == "photo" {
            menu_items.push(blocks::menu_item(
                &mut b.sel,
                "viewer/menu/edited-copy",
                &words::edited_copy_action(EN),
                Handler::Tag("edited-copy".to_owned()),
            ));
        }
        menu_items.push(blocks::menu_item(
            &mut b.sel,
            "viewer/menu/slideshow",
            &words::menu_slideshow(EN),
            Handler::Open(format!("photos/slideshow/{}", self.id)),
        ));
        menu_items.push(blocks::menu_item(
            &mut b.sel,
            "viewer/menu/download",
            &words::menu_download(EN),
            Handler::Tag("download".to_owned()),
        ));
        let (archive_label, archive_tag) = if photo.archived {
            (words::verb_unarchive(EN), "unarchive")
        } else {
            (words::verb_archive(EN), "archive")
        };
        menu_items.push(blocks::menu_item(
            &mut b.sel,
            "viewer/menu/archive",
            &archive_label,
            Handler::Tag(archive_tag.to_owned()),
        ));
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
                &words::verb_send_copy(EN),
                "Share",
                Handler::Tag("send-copy".to_owned()),
                false,
            ),
            verb(
                &mut b.sel,
                "star",
                &star_label,
                "Star",
                Handler::Act(star_act),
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
                    action.enabled = photo.form == "photo";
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

        let coming = restoring(
            b.door,
            std::iter::once((photo.id.as_str(), photo.blob.as_str())),
        )
        .is_some_and(|restoring| restoring.coming.contains(&photo.id));
        let (original_note, original_load) = if coming {
            (
                words::original_coming_note(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "viewer/original-load",
                    &words::original_coming_load(EN),
                    "",
                    Handler::Tag("original:load".to_owned()),
                )),
            )
        } else {
            (String::new(), None)
        };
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
            original_error: self.original_error.clone().unwrap_or_default(),
            details_open: self.details_open,
            slideshow: false,
            slideshow_interval_ms: 0,
            toolbar,
            title: String::new(),
            subtitle: String::new(),
            close_selector_id: String::new(),
            strip: strip_items(&position),
            owns_chrome: false,
        };

        let stamp = local.stamp.as_str();
        let page_title = stamp_date(short_day(stamp));
        let mut stamp_line = vec![b.door.clock_at(stamp)];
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
            return match self.gallery.at(e.door, &self.id, page.index) {
                Ok(id) if id == self.id => Outcome::default(),
                Ok(id) => Outcome::swap(&format!("photos/photo/{id}")),
                Err(why) => Outcome::refuse(&why),
            };
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if tag == "edited-copy" {
            return Outcome::push(&format!("photos/photo/{}/edited-copy", self.id));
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
            "send-copy" => send_copy(e, &self.id),
            "original:unavailable" => {
                self.original_error = Some(shared::original_unavailable(EN));
                Outcome::default()
            }
            "download" | "original:load" => {
                self.original_error = None;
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
                if tag == "download" {
                    return super::export::download_original(e, &photo.blob);
                }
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
        let position = match self.gallery.position(b, &photo.id, photo.archived) {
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
            match self.gallery.at(e.door, &self.id, page.index) {
                Ok(id) => self.id = id,
                Err(why) => return Outcome::refuse(&why),
            }
        }
        Outcome::default()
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
        let albums = match b.pages(&reads::ALBUMS, &Args::new(), self.loaded, LastPage::Keep) {
            Ok(albums) => albums,
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::add_to_album(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if albums.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Layers", "photos"),
                &words::empty_albums_title(EN),
                &words::empty_albums_body(EN),
                None,
            ));
        } else {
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
            let mut sec = blocks::section(&mut b.sel, "section/albums", &words::section_albums(EN))
                .blocks(rows);
            if albums.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/albums/more");
            }
            content.push(sec.into_block());
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::add_to_album(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        let Some(album_id) = tag.strip_prefix("add:") else {
            return Outcome::default();
        };
        let mut last = None;
        for id in &self.ids {
            let act = Act::new(
                "edge.add",
                json!({ "from": album_id, "rel": "contains", "to": id }),
            );
            match e.door.act(&act) {
                Ok(done) => last = Some(done),
                Err(refused) => return Outcome::refuse(&refused.0),
            }
        }
        match last {
            Some(done) if self.ids.len() == 1 => committed_pop(done, &words::added_to_album(EN)),
            _ => {
                let mut out = Outcome::say(&words::added_to_album(EN));
                out.nav = super::screen::Nav::Pop;
                out
            }
        }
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
        let members = match b.pages(
            &reads::ALBUM_MEMBERS,
            &Args::new().text("album", &self.id),
            self.loaded,
            LastPage::Keep,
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
            let sections = build_photo_sections(
                &mut b.sel,
                &members.rows,
                wire::RoomPhotoZoom::All,
                false,
                b.ui.selecting(),
                |id| b.ui.is_picked(id),
            );
            let next_page = if members.next.is_some() {
                b.sel.next_page("grid/more", "grid")
            } else {
                String::new()
            };
            content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
                ..Default::default()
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
                        Handler::Open(add_route.clone()),
                    ),
                    trash,
                ],
            )],
            &mut b.sel,
        );

        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let actions = selection_actions(&mut b.sel, &picked);
        let sel_label = words::selected_count(EN, picked.len() as u64);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&album.title)
            .subtitle(&count_str)
            .back(&mut b.sel, &words::collections_title(EN))
            .key(
                &mut b.sel,
                "header/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_to_album(EN),
                Handler::Open(add_route),
            )
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
            .key(
                &mut b.sel,
                "header/select",
                wire::RoomKeyRole::Verb,
                "",
                &shared::menu_select(EN),
                Handler::SelectMode(true),
            )
            .selection(&mut b.sel, b.ui, &sel_label, actions)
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

/// The picker (PhotosPicker): the library as a grid to choose many from, the album's own photos
/// marked already in it, and "Add N" for the chosen ones.
struct AddPhotosToAlbum {
    album_id: String,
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
        let mut content = Vec::new();
        if library.rows.is_empty() {
            content.push(blocks::empty(
                glyph("Image", "photos"),
                &words::empty_library_title(EN),
                &words::empty_library_body(EN),
                None,
            ));
        } else {
            let mut tiles = Vec::new();
            let mut any_already = false;
            for photo in &library.rows {
                let already = b
                    .all(&reads::PHOTO_ALBUMS, &Args::new().text("id", &photo.id))
                    .is_ok_and(|albums| albums.iter().any(|album| album.id == self.album_id));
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
                ..Default::default()
            }));
            if b.ui.picked_count() == 0 {
                content.push(blocks::prose(&words::picker_note(EN)));
            }
        }
        let chosen = b.ui.picked_count() as u64;
        let frame = room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back(&mut b.sel, &shared::kit_cancel(EN));
        let frame = if chosen > 0 {
            let add = blocks::action(
                &mut b.sel,
                "picker/add",
                &words::picker_add(EN, chosen),
                "",
                Handler::Tag("add".to_owned()),
            );
            frame
                .foot(add)
                .foot_text(&words::picker_chosen(EN, chosen), &words::picker_note(EN))
                .foot_intro()
        } else {
            frame
        };
        frame.ready(content).build()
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
        // There is no one command for many members, so each is its own write and none is undone.
        for id in &ids {
            let act = Act::new(
                "edge.add",
                json!({ "from": self.album_id, "rel": "contains", "to": id }),
            );
            if let Err(refused) = e.door.act(&act) {
                return Outcome::refuse(&refused.0);
            }
        }
        e.ui.select_mode(false);
        let mut out = Outcome::say(&words::added_to_album(EN));
        out.nav = super::screen::Nav::Pop;
        out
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
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => {
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Leave(self.id.clone());
                    out
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct Collections {
    loaded: usize,
}

impl RoomScreen for Collections {
    fn key(&self) -> String {
        COLLECTIONS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_view::page(
            b,
            COLLECTIONS,
            search_view::Results {
                title: &words::collections_title(EN),
                placeholder: &words::search_placeholder(EN),
                kinds: SEARCHED,
                mark: glyph("Search", "photos"),
                nothing: &words::empty_search_title(EN),
                no_match: &words::empty_search_body(EN),
            },
            photos_band,
            |b, term| search_content(b, term, false),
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
                count_of(&shelves, key),
                None,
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

        let new_album = blocks::action(
            &mut b.sel,
            "albums/new",
            &words::add_album(EN),
            "Plus",
            Handler::Open(NEW_ALBUM.to_owned()),
        );
        let album_block = if albums.rows.is_empty() {
            blocks::empty(
                glyph("Layers", "photos"),
                &words::empty_albums_title(EN),
                &words::empty_albums_body(EN),
                None,
            )
        } else {
            blocks::photo_shelves(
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
            )
        };
        let mut sec = blocks::section(&mut b.sel, "section/albums", &words::section_albums(EN))
            .style(wire::RoomSectionStyle::Title)
            .trailing(new_album)
            .blocks(vec![album_block]);
        if albums.next.is_some() {
            sec = sec.next_page(&mut b.sel, "section/albums/more");
        }
        content.push(sec.into_block());

        content.push(utilities(b));

        let band = photos_band(b, COLLECTIONS);
        room(wire::RoomKind::AppPlace, COLLECTIONS)
            .title(&words::collections_title(EN))
            .band(band)
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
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

#[derive(Clone, Copy)]
enum Shelf {
    Starred,
    Archived,
    Videos,
    Unplaced,
}

/// A pinned shelf opened from Collections: the starred, archived or video photos, as a grid.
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
            Shelf::Archived => SHELF_ARCHIVED,
            Shelf::Videos => SHELF_VIDEOS,
            Shelf::Unplaced => UNPLACED,
        }
        .to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let (title, answer) = match self.shelf {
            Shelf::Starred => (
                words::filter_starred(EN),
                b.pages(&reads::STARRED, &Args::new(), self.loaded, LastPage::Keep),
            ),
            Shelf::Archived => (
                words::shelf_archived(EN),
                b.pages(&reads::ARCHIVED, &Args::new(), self.loaded, LastPage::Keep),
            ),
            Shelf::Videos => (
                words::filter_videos(EN),
                b.pages(
                    &reads::BY_FORM,
                    &Args::new().text("form", "video"),
                    self.loaded,
                    LastPage::Keep,
                ),
            ),
            Shelf::Unplaced => (
                words::unplaced_title(EN),
                b.pages(&reads::UNPLACED, &Args::new(), self.loaded, LastPage::Keep),
            ),
        };
        let back = if matches!(self.shelf, Shelf::Unplaced) {
            words::places_title(EN)
        } else {
            words::collections_title(EN)
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &key)
                    .title(&title)
                    .back(&mut b.sel, &back)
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
            let sections = build_photo_sections(
                &mut b.sel,
                &answer.rows,
                wire::RoomPhotoZoom::All,
                false,
                false,
                |_| false,
            );
            let next_page = if answer.next.is_some() {
                b.sel.next_page("grid/more", "grid")
            } else {
                String::new()
            };
            vec![blocks::photo_grid(wire::RoomPhotoGrid {
                zoom: wire::RoomPhotoZoom::Unspecified as i32,
                sections,
                next_page_selector_id: next_page,
                viewer: None,
                ..Default::default()
            })]
        };
        room(wire::RoomKind::PushedPage, &key)
            .title(&title)
            .back(&mut b.sel, &back)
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
                &words::empty_places_title(EN),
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
                    card.action = Some(blocks::action(
                        &mut b.sel,
                        &format!("place/{id}/name"),
                        &words::places_name_this(EN),
                        "",
                        Handler::Open(format!("photos/place/{id}/rename")),
                    ));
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

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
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
            .menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu)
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
        .required();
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
    original: String,
    error: Option<String>,
}

impl RenamePlaceForm {
    fn new(id: String) -> Self {
        Self {
            id,
            initialized: false,
            original: String::new(),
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
                self.original = place.title;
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
                dirty: name_val != self.original,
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
                vec![blocks::empty(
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
            wire::shell_effect::Kind::PhotoDelete(wire::ShellPhotoDelete { items: requests }),
        )
    }
}

/// DELETE, ASKED ONCE (#1219): a photograph the camera roll holds is deleted from Centraid and the
/// phone, behind the phone's own confirmation, or removed from Centraid only. The vault is the
/// photograph's backup, so removing here never deletes the phone's copy unless the member says so.
struct DeleteChoice {
    ids: Vec<String>,
    pending: Option<Vec<wire::Releasable>>,
}

impl RoomScreen for DeleteChoice {
    fn key(&self) -> String {
        format!("{DELETE_CHOICE}{}", self.ids.join(","))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let count = self.ids.len() as u64;
        let title = words::delete_phone_title(EN, count);
        let warning = match originals_of(b.door, &self.ids) {
            Ok(photos) => unbacked_warning(b.door, &photos),
            Err(_) => words::unbacked_up_warning_many(EN, count),
        };
        let mut content = vec![
            blocks::hero(&title)
                .line(&words::delete_phone_body(EN))
                .block(),
        ];
        if !warning.is_empty() {
            content.push(blocks::prose(&warning));
        }
        content.push(blocks::action_stack(vec![
            blocks::destructive(
                &mut b.sel,
                "delete/both",
                &words::delete_phone_both(EN),
                "Trash",
                Handler::Tag("both".to_owned()),
            ),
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
            "only" => trash(e, &self.ids),
            "both" => {
                if !e.door.photo_delete_supported() {
                    return Outcome::refuse(&words::delete_phone_failed(EN));
                }
                let Ok(photos) = originals_of(e.door, &self.ids) else {
                    return Outcome::refuse(&words::delete_phone_failed(EN));
                };
                let items = library_items_of(e.door, &photos);
                if items.is_empty() {
                    return trash(e, &self.ids);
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
                                let mut out =
                                    Outcome::done(&words::delete_phone_done(EN), done.undo);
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
                Ok(done) => Outcome::done(&words::roll_gone_deleted(EN), done.undo),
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
        let answer = match b.pages(&reads::TRASH, &Args::new(), self.loaded, LastPage::Keep) {
            Ok(answer) => answer,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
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
            let photos: Vec<wire::RoomPhotoTile> = answer
                .rows
                .iter()
                .filter(|row| row.kind == "photo")
                .map(|row| {
                    let title = if row.title.is_empty() {
                        shared::trash_bare_photo(EN)
                    } else {
                        row.title.clone()
                    };
                    let left = fill(
                        &shared::days_count(EN, days_left(b.door, &row.purge_at)),
                        &[("n", &days_left(b.door, &row.purge_at).to_string())],
                    );
                    let erases = super::said::trash_line(EN, b.door, &row.purge_at);
                    wire::RoomPhotoTile {
                        selector_id: b.sel.on(
                            format!("trash/{}", row.id),
                            Handler::Open(format!("{OPEN_TRASHED}{}/{}", row.id, row.purge_at)),
                        ),
                        kind: wire::RoomPhotoTileKind::Photo as i32,
                        thumb: Some(wire::RoomThumb {
                            r#ref: row.id.clone(),
                            alt: title.clone(),
                            ..Default::default()
                        }),
                        badge: left,
                        a11y_label: format!("{title}. {erases}"),
                        ..Default::default()
                    }
                })
                .collect();
            if !photos.is_empty() {
                content.push(blocks::photo_grid(wire::RoomPhotoGrid {
                    zoom: wire::RoomPhotoZoom::All as i32,
                    sections: vec![wire::RoomPhotoSection {
                        tiles: photos,
                        ..Default::default()
                    }],
                    in_page: true,
                    ..Default::default()
                }));
            }
            // ALBUMS AND PLACES have no picture, so they keep the row.
            let rows: Vec<_> = answer
                .rows
                .iter()
                .filter(|row| row.kind != "photo")
                .map(|row| {
                    let meta = super::said::trash_line(EN, b.door, &row.purge_at);
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &titled(&row.title),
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
            let mut trash = blocks::trash(blocks::glyph("Image", "photos"), rows, Some(empty_btn));
            if answer.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/more", "trash");
            }
            content.push(blocks::trash_block(trash));
        }
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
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

const OPEN_TRASHED: &str = "photos/trash/open/";

fn titled(title: &str) -> String {
    if title.is_empty() {
        shared::trash_untitled(EN)
    } else {
        title.to_owned()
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

/// One trashed photo, large, with the two things that can be done to it.
struct TrashedOpen {
    id: String,
    purge_at: String,
}

impl RoomScreen for TrashedOpen {
    fn key(&self) -> String {
        format!("{OPEN_TRASHED}{}/{}", self.id, self.purge_at)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let left = days_left(b.door, &self.purge_at);
        let title = fill(
            &shared::days_left_count(EN, left),
            &[("n", &left.to_string())],
        );
        let media = blocks::media(
            &mut b.sel,
            "trash/photo",
            wire::RoomMediaKind::Image,
            wire::RoomThumb {
                r#ref: self.id.clone(),
                alt: shared::trash_noun_photo(EN),
                ..Default::default()
            },
            Handler::Tag("photo".to_owned()),
        );
        let purge = blocks::destructive(
            &mut b.sel,
            "trash/purge",
            &shared::trash_purge(EN),
            "",
            Handler::Open(format!("photos/trash/purge/{}", self.id)),
        );
        let mut restore = blocks::action(
            &mut b.sel,
            "trash/restore",
            &shared::trash_restore(EN),
            "",
            Handler::Act(Act::new("entity.restore", json!({ "ids": [&self.id] })).then_back()),
        );
        restore.primary = true;
        let erases = super::said::trash_line(EN, b.door, &self.purge_at);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&erases)
            .back(&mut b.sel, &shared::trash_title(EN))
            .ready(vec![
                blocks::media_block(media),
                blocks::key_row(vec![purge, restore]),
            ])
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, _tag: &str, _input: &Input) -> Outcome {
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
        let lead = if kind == "photo" {
            words::purge_goes_too(EN)
        } else {
            shared::trash_purge_lead(EN)
        };
        let body = format!("{lead} {}", shared::trash_cannot_undo(EN));
        let warning = if kind == "photo" {
            match b.run(&reads::TRASHED_BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer
                    .rows
                    .into_iter()
                    .next()
                    .map(|photo| {
                        unbacked_warning(
                            b.door,
                            &[Originals {
                                still: photo.blob,
                                motion: photo.motion_blob,
                            }],
                        )
                    })
                    .unwrap_or_else(|| words::unbacked_up_warning_one(EN)),
                Err(_) => words::unbacked_up_warning_one(EN),
            }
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
        let photos = b.pages(
            &reads::TRASH_PHOTOS,
            &Args::new(),
            EMPTY_TRASH_COUNTED,
            LastPage::Keep,
        );
        let (title, body, confirm_label, warning) = match photos {
            Ok(answer) => {
                let warning = if answer.next.is_some() {
                    words::unbacked_up_empty_warning(EN)
                } else if answer.rows.is_empty() {
                    String::new()
                } else {
                    let photos: Vec<_> = answer
                        .rows
                        .into_iter()
                        .map(|row| Originals {
                            still: row.blob,
                            motion: row.motion_blob,
                        })
                        .collect();
                    unbacked_warning(b.door, &photos)
                };
                (
                    shared::trash_empty_title(EN),
                    shared::trash_empty_body(EN),
                    shared::trash_empty_action(EN),
                    warning,
                )
            }
            Err(refused) => {
                return room(wire::RoomKind::Sheet, "photos/trash/empty")
                    .title(&shared::trash_empty_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let block = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: &warning,
                confirm_label: &confirm_label,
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
        let result = Gallery::default().position(&mut build, "photo:current", false);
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
            answer: wire::RestoreStateResponse { progress, not_back },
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
        assert_eq!(owed.sentence, "Restoring photos. 410 of 1,282 back.");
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
}
