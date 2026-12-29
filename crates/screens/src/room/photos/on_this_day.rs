//! On this day: a row of cards at the top of Collections, one per past year that holds photos taken on
//! today's date. Date only: nothing is scored or made. A day with no past photos draws no row.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;

use super::super::blocks::{self, glyph};
use super::super::door::{Door, Refused};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, LastPage, Outcome, RoomScreen};
use super::super::selector::Handler;
use super::gallery::{self, Scope};
use super::{EN, taken_wall};
use crate::kit::civil;
use crate::strings::{photos as words, shared};

pub(in crate::room) const ROUTE: &str = "photos/on-this-day/";
const DAY_MS: i64 = 86_400_000;
const YEARS_BACK: i32 = 30;
/// The most photos one past day shows.
const DAY_ROWS: usize = 200;

/// The instants a day can fall on, whichever zone it was lived in.
pub(super) fn around(day: &str) -> Args {
    let epoch_day = civil::epoch_day_of(day).unwrap_or(0);
    Args::new()
        .int("from", (epoch_day - 1) * DAY_MS)
        .int("to", (epoch_day + 2) * DAY_MS)
}

pub(super) fn taken_on(
    door: &dyn Door,
    rows: Vec<reads::PhotoTile>,
    day: &str,
) -> Vec<reads::PhotoTile> {
    rows.into_iter()
        .rev()
        .filter(|tile| {
            tile.taken_at.as_deref().is_some_and(|taken| {
                taken_wall(door, taken, tile.offset_min).get(..10) == Some(day)
            })
        })
        .collect()
}

pub(super) fn photos_on(b: &mut Build<'_>, day: &str) -> Result<Vec<reads::PhotoTile>, Refused> {
    let page = b.pages(
        &reads::TAKEN_BETWEEN,
        &around(day),
        DAY_ROWS,
        LastPage::Keep,
    )?;
    Ok(taken_on(b.door, page.rows, day))
}

fn years_ago_title(years: i32) -> String {
    words::years_ago(EN, u64::try_from(years).unwrap_or(1))
}

/// The section for the top of Collections, or none on a day with nothing from a past year.
pub(super) fn section(b: &mut Build<'_>) -> Result<Option<wire::RoomBlock>, Refused> {
    let today = b.door.today();
    let Some(this_year) = today.get(..4).and_then(|year| year.parse::<i32>().ok()) else {
        return Ok(None);
    };
    let Some(month_day) = today.get(5..10).map(str::to_owned) else {
        return Ok(None);
    };
    let mut cards = Vec::new();
    for year in (this_year - YEARS_BACK..this_year).rev() {
        let day = format!("{year:04}-{month_day}");
        let tiles = photos_on(b, &day)?;
        let Some(cover) = tiles.last() else {
            continue;
        };
        let title = years_ago_title(this_year - year);
        let videos = tiles.iter().filter(|tile| tile.form == "video").count();
        let count_label = gallery::counted(tiles.len(), videos);
        cards.push(wire::RoomPhotoShelf {
            selector_id: b.sel.on(
                format!("otd/{year}"),
                Handler::Open(format!("{ROUTE}{day}")),
            ),
            a11y_label: format!("{}, {title}, {count_label}", words::on_this_day(EN)),
            title,
            count_label,
            cover: Some(wire::RoomThumb {
                r#ref: cover.id.clone(),
                alt: cover.title.clone(),
                hue_key: "photos".to_owned(),
                ..Default::default()
            }),
            glyph: Some(glyph("Image", "photos")),
            ..Default::default()
        });
    }
    if cards.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        blocks::section(&mut b.sel, "section/on-this-day", &words::on_this_day(EN))
            .style(wire::RoomSectionStyle::Title)
            .count_label(&civil::yearly(
                EN,
                &format!("--{}", today.get(5..).unwrap_or_default()),
            ))
            .blocks(vec![blocks::photo_shelves(cards)])
            .into_block(),
    ))
}

/// One past day's photos, opened from a card as an ordinary grid.
pub(super) struct DayPage {
    day: String,
}

impl DayPage {
    pub(super) fn of(day: &str) -> Option<Self> {
        civil::epoch_day_of(day).map(|_| Self {
            day: day.to_owned(),
        })
    }
}

impl RoomScreen for DayPage {
    fn key(&self) -> String {
        format!("{ROUTE}{}", self.day)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let years = today
            .get(..4)
            .and_then(|year| year.parse::<i32>().ok())
            .zip(self.day.get(..4).and_then(|year| year.parse::<i32>().ok()))
            .map_or(1, |(now, then)| (now - then).max(1));
        let title = years_ago_title(years);
        let tiles = match photos_on(b, &self.day) {
            Ok(tiles) => tiles,
            Err(err) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&title)
                    .back_from(b, &words::collections_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut line = civil::long(EN, &self.day, &today);
        if !tiles.is_empty() {
            let videos = tiles.iter().filter(|tile| tile.form == "video").count();
            line = format!("{line} · {}", gallery::counted(tiles.len(), videos));
        }
        let content = if tiles.is_empty() {
            vec![blocks::empty(
                glyph("Image", "photos"),
                &words::empty_filtered_photos(EN),
                None,
            )]
        } else {
            vec![super::grid_of(
                b,
                &tiles,
                &Scope::Day(self.day.clone()),
                false,
                String::new(),
            )]
        };
        let mut page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .subtitle(&line)
            .back_from(b, &words::collections_title(EN));
        let from_photos = b
            .parent_key
            .as_deref()
            .is_some_and(|key| key.split('/').next() == Some(super::PHOTOS));
        if !from_photos {
            page = page.lead(wire::RoomKey {
                selector_id: b
                    .sel
                    .on("header/library", Handler::Open(super::PHOTOS.to_owned())),
                role: wire::RoomKeyRole::Verb as i32,
                label: words::filter_all_photos(EN),
                icon: "ChevronRight".to_owned(),
                enabled: true,
                ..Default::default()
            });
        }
        page.ready(content).build()
    }

    fn on(&mut self, _e: &mut Event<'_>, _tag: &str, _input: &Input) -> Outcome {
        Outcome::default()
    }
}
