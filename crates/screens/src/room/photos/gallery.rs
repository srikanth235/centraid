//! The lists a photo is opened from, and the photos beside it in each. Every list keeps the
//! Library's order: the oldest first and the newest last.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::{Args, Read};

use super::super::door::{Door, Refused};
use super::super::screen::Build;
use super::{EN, on_this_day};
use crate::backup::line::grouped;
use crate::strings::{fill, photos as words, shared};

/// How far the strip reaches to either side of the photo on screen.
const BESIDE: usize = 7;

/// Where a photo was opened from, which is what swiping stays inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::room) enum Scope {
    Library,
    Starred,
    Archived,
    Videos,
    Unplaced,
    Album(String),
    Place(String),
    Tag(String),
    Day(String),
    Found,
}

impl Scope {
    /// The photo and the list named by the end of a route: `{id}` or `{id}/in/{list}`.
    pub(super) fn split(rest: &str) -> Option<(&str, Self)> {
        let Some((id, list)) = rest.split_once("/in/") else {
            return Some((rest, Self::Library));
        };
        let scope = match list {
            "starred" => Self::Starred,
            "archived" => Self::Archived,
            "videos" => Self::Videos,
            "unplaced" => Self::Unplaced,
            "found" => Self::Found,
            _ => {
                let (kind, of) = list.split_once(':')?;
                match kind {
                    "album" => Self::Album(of.to_owned()),
                    "place" => Self::Place(of.to_owned()),
                    "tag" => Self::Tag(of.to_owned()),
                    "day" => Self::Day(of.to_owned()),
                    _ => return None,
                }
            }
        };
        Some((id, scope))
    }

    fn within(&self, route: &str) -> String {
        match self {
            Self::Library => route.to_owned(),
            Self::Starred => format!("{route}/in/starred"),
            Self::Archived => format!("{route}/in/archived"),
            Self::Videos => format!("{route}/in/videos"),
            Self::Unplaced => format!("{route}/in/unplaced"),
            Self::Album(id) => format!("{route}/in/album:{id}"),
            Self::Place(id) => format!("{route}/in/place:{id}"),
            Self::Tag(id) => format!("{route}/in/tag:{id}"),
            Self::Day(day) => format!("{route}/in/day:{day}"),
            Self::Found => format!("{route}/in/found"),
        }
    }

    pub(in crate::room) fn photo(&self, id: &str) -> String {
        self.within(&format!("photos/photo/{id}"))
    }

    pub(super) fn slideshow(&self, id: &str) -> String {
        self.within(&format!("photos/slideshow/{id}"))
    }

    fn read(&self) -> Option<(&'static Read<reads::Ordered>, Args)> {
        let args = Args::new();
        Some(match self {
            Self::Starred => (&reads::STARRED_ORDER, args),
            Self::Archived => (&reads::ARCHIVED_ORDER, args),
            Self::Videos => (&reads::VIDEO_ORDER, args),
            Self::Unplaced => (&reads::UNPLACED_ORDER, args),
            Self::Album(id) => (&reads::ALBUM_ORDER, args.text("album", id)),
            Self::Place(id) => (&reads::PLACE_ORDER, args.text("place", id)),
            Self::Tag(id) => (&reads::TAG_ORDER, args.text("tag", id)),
            Self::Library | Self::Day(_) | Self::Found => return None,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) previous: Option<String>,
    pub(super) next: Option<String>,
    pub(super) index: usize,
    pub(super) count: usize,
    around: Vec<(usize, String)>,
    rank: Option<reads::LibraryRank>,
}

impl Position {
    fn of(ids: &[String], index: usize) -> Self {
        let start = index.saturating_sub(BESIDE);
        let end = (index + BESIDE + 1).min(ids.len());
        Self {
            previous: index.checked_sub(1).map(|at| ids[at].clone()),
            next: ids.get(index + 1).cloned(),
            index,
            count: ids.len(),
            around: (start..end).map(|at| (at, ids[at].clone())).collect(),
            rank: None,
        }
    }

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
                .int("older", i64::try_from(index).ok()?)
                .int(
                    "newer",
                    i64::try_from(self.count.checked_sub(index + 1)?).ok()?,
                ),
        )
    }

    pub(super) fn strip(&self) -> Vec<wire::RoomPhotoStripItem> {
        if self.around.len() < 2 {
            return Vec::new();
        }
        self.around
            .iter()
            .map(|(at, id)| wire::RoomPhotoStripItem {
                thumb: Some(wire::RoomThumb {
                    r#ref: id.clone(),
                    alt: fill(
                        &words::photo_counter(EN),
                        &[
                            ("index", &(at + 1).to_string()),
                            ("count", &self.count.to_string()),
                        ],
                    ),
                    ..Default::default()
                }),
                index: u32::try_from(*at).unwrap_or(u32::MAX),
                current: *at == self.index,
            })
            .collect()
    }
}

struct List {
    scope: Scope,
    stamp: reads::Stamp,
    photos: Arc<reads::Ordered>,
}

#[derive(Default)]
struct Held {
    strip: Option<Arc<Position>>,
    list: Option<List>,
    found: Arc<Vec<String>>,
}

// Replacing the viewer creates a new screen. Share only the most recent strip and list within this
// room registry, never across runtimes.
#[derive(Default, Clone)]
pub(super) struct Gallery(Arc<Mutex<Held>>);

impl Gallery {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The photos of the search on screen, as it shows them.
    pub(super) fn found(&self, ids: Vec<String>) {
        self.held().found = Arc::new(ids);
    }

    /// Every photo of one list. The same list of an unchanged vault is not gathered again.
    pub(super) fn list(
        &self,
        b: &mut Build<'_>,
        scope: &Scope,
    ) -> Result<Arc<reads::Ordered>, Refused> {
        let Some((read, args)) = scope.read() else {
            return match scope {
                Scope::Day(day) => {
                    let taken = on_this_day::photos_on(b, day)?;
                    Ok(Arc::new(ordered(taken)))
                }
                _ => Ok(self.of_the_search()),
            };
        };
        b.read(&read.decl);
        let stamp = b.run(&reads::STAMP, &Args::new())?.rows.pop();
        if let Some(list) = self
            .held()
            .list
            .as_ref()
            .filter(|list| list.scope == *scope && Some(&list.stamp) == stamp.as_ref())
        {
            return Ok(Arc::clone(&list.photos));
        }
        let photos = Arc::new(b.run(read, &args)?.rows.pop().unwrap_or_default());
        if let Some(stamp) = stamp {
            self.held().list = Some(List {
                scope: scope.clone(),
                stamp,
                photos: Arc::clone(&photos),
            });
        }
        Ok(photos)
    }

    fn of_the_search(&self) -> Arc<reads::Ordered> {
        let ids = Arc::clone(&self.held().found);
        Arc::new(reads::Ordered {
            ids: ids.to_vec(),
            videos: 0,
        })
    }

    /// Where a photo stands in the list it was opened from. One that has just left the list (its star
    /// taken off) keeps its place until the member moves on.
    pub(super) fn position(
        &self,
        b: &mut Build<'_>,
        scope: &Scope,
        id: &str,
        archived: bool,
    ) -> Result<Arc<Position>, Refused> {
        if *scope == Scope::Library && !archived {
            return self.in_library(b, id);
        }
        let place = |photos: &reads::Ordered| {
            photos
                .ids
                .iter()
                .position(|other| other == id)
                .map(|at| Arc::new(Position::of(&photos.ids, at)))
        };
        let before = self
            .held()
            .list
            .as_ref()
            .filter(|list| list.scope == *scope)
            .map(|list| Arc::clone(&list.photos));
        let now = match scope {
            Scope::Library => None,
            _ => place(&*self.list(b, scope)?),
        };
        Ok(now
            .or_else(|| place(before.as_deref()?))
            .unwrap_or_else(|| Arc::new(Position::of(&[id.to_owned()], 0))))
    }

    fn in_library(&self, b: &mut Build<'_>, id: &str) -> Result<Arc<Position>, Refused> {
        let args = self
            .held()
            .strip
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
        rows.sort_unstable_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        let failed = || Refused(shared::read_failed(EN));
        let at = rows
            .iter()
            .position(|row| row.rank.is_some())
            .ok_or_else(failed)?;
        let rank = rows[at].rank.take().ok_or_else(failed)?;
        let index = usize::try_from(rank.older).map_err(|_| failed())?;
        let count = index
            .checked_add(usize::try_from(rank.newer).map_err(|_| failed())?)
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
        self.held().strip = Some(Arc::clone(&position));
        Ok(position)
    }

    /// The photo at `index` of the list `current` was opened from.
    pub(super) fn at(
        &self,
        door: &dyn Door,
        scope: &Scope,
        current: &str,
        index: u32,
    ) -> Result<String, String> {
        if *scope == Scope::Library {
            return self.at_in_library(door, current, index);
        }
        let held = self
            .held()
            .list
            .as_ref()
            .filter(|list| list.scope == *scope)
            .map(|list| Arc::clone(&list.photos));
        let photos = match held {
            Some(held) => held,
            None => self
                .read_again(door, scope)
                .map_err(|_| shared::read_failed(EN))?,
        };
        photos
            .ids
            .get(index as usize)
            .cloned()
            .ok_or_else(|| words::not_found(EN))
    }

    fn read_again(&self, door: &dyn Door, scope: &Scope) -> Result<Arc<reads::Ordered>, Refused> {
        if let Some((read, args)) = scope.read() {
            let mut rows = door
                .reader()?
                .run(read, &args)
                .map_err(Refused::unread)?
                .rows;
            return Ok(Arc::new(rows.pop().unwrap_or_default()));
        }
        let Scope::Day(day) = scope else {
            return Ok(self.of_the_search());
        };
        let rows = door
            .reader()?
            .all(&reads::TAKEN_BETWEEN, &on_this_day::around(day))
            .map_err(Refused::unread)?;
        Ok(Arc::new(ordered(on_this_day::taken_on(door, rows, day))))
    }

    fn at_in_library(&self, door: &dyn Door, current: &str, index: u32) -> Result<String, String> {
        let held = self.held().strip.clone();
        let displayed = held.as_ref().filter(|p| p.target(p.index) == Some(current));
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

fn ordered(tiles: Vec<reads::PhotoTile>) -> reads::Ordered {
    reads::Ordered {
        videos: tiles.iter().filter(|tile| tile.form == "video").count(),
        ids: tiles.into_iter().map(|tile| tile.id).collect(),
    }
}

/// The tiles of the photos named, in the order they are named.
pub(super) fn tiles(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<reads::PhotoTile>, Refused> {
    let mut tiles = Vec::with_capacity(ids.len());
    for page in ids.chunks(reads::TILES_AT_ONCE) {
        let mut rows = b.run(&reads::TILES, &reads::tiles_of(page))?.rows;
        rows.sort_by_cached_key(|tile| page.iter().position(|id| *id == tile.id));
        tiles.extend(rows);
    }
    Ok(tiles)
}

pub(super) fn photo_count(photos: u64) -> String {
    fill(
        &words::photos_count(EN, photos),
        &[("count", &grouped(photos))],
    )
}

pub(in crate::room) fn counted(total: usize, videos: usize) -> String {
    let photos = total.saturating_sub(videos) as u64;
    let videos = videos as u64;
    if videos == 0 {
        return photo_count(photos);
    }
    let clips = fill(
        &words::videos_count(EN, videos),
        &[("count", &grouped(videos))],
    );
    if photos == 0 {
        clips
    } else {
        format!("{}, {clips}", photo_count(photos))
    }
}

#[test]
fn finished_counts_keep_the_import_grouping_and_the_right_plural() {
    assert_eq!(counted(0, 0), "0 photos");
    assert_eq!(counted(2, 1), "1 photo, 1 video");
    assert_eq!(counted(999, 0), "999 photos");
    assert_eq!(counted(1_000, 0), "1,000 photos");
    assert_eq!(counted(4_167, 457), "3,710 photos, 457 videos");
    assert_eq!(counted(10_002, 10_001), "1 photo, 10,001 videos");
    assert_eq!(counted(1_000_000, 1_000_000), "1,000,000 videos");
}
