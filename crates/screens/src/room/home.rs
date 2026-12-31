use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{
    docs as doc_reads, entity as entity_reads, health as health_reads, notes as note_reads,
    photos as photo_reads, reminders as task_reads,
};
use centraid_domain::read::Args;

use super::blocks::{self, glyph};
use super::calendar::{self, now_minute_of};
use super::first;
use super::frame::{self, room};
use super::health;
use super::money;
use super::notes;
use super::people;
use super::reminders;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use super::setup;
use super::shell::{self, HOME, OPEN_BACKUP, SETTINGS};
use super::widgets;
use crate::strings::{
    Locale, fill, home as home_words, room as words, settings as settings_words, shared,
};

pub const CHAT: &str = "chat";
pub const NOTES: &str = "notes";
pub const DOCS: &str = "docs";
pub const PHOTOS: &str = "photos";
pub const HEALTH: &str = "health";
pub const LOCKER: &str = "locker";

const EN: Locale = Locale::En;
/// How many of today's events a calendar widget lists; the rest are counted.
const DAY_EVENTS: usize = 2;
/// How many owed titles a reminders widget lists.
const DUE_TITLES: usize = 3;
/// How many past years On this day looks back.
const ON_THIS_DAY_YEARS: i32 = 30;
/// The newest photographs a mosaic draws: the board's five.
const PHOTO_CELLS: usize = 5;
const BACKUP_TABLES: [&str; 1] = ["backup"];

#[must_use]
pub fn registry() -> Registry {
    Registry::new().exact(HOME, || Box::<Home>::default())
}

pub(super) fn route_for_entity(kind: &str, id: &str) -> String {
    match kind {
        "person" => format!("person/{id}"),
        "touch" => format!("people/touch/{id}/person"),
        "event" => format!("calendar/event/{id}"),
        "task" => format!("reminders/task/{id}"),
        "task_filter" => super::reminders_filter::route(id),
        "transaction" => format!("money/txn/{id}"),
        "account" => format!("money/account/{id}"),
        "goal" => format!("money/goal/{id}"),
        "note" => format!("notes/note/{id}"),
        "document" => format!("docs/doc/{id}"),
        "photo" => format!("photos/photo/{id}"),
        "workout" => format!("health/workout/{id}"),
        "reading" => format!("health/reading/{id}/edit"),
        "thread" => format!("chat/{id}"),
        "place" => format!("photos/place/{id}"),
        "locker_item" => format!("locker/item/{id}"),
        _ if centraid_vault::lookups::CONTAINER_KIND.contains(&kind) => {
            route_for_container(kind, id)
        }
        _ => HOME.to_owned(),
    }
}

pub(super) fn route_for_versions(kind: &str, id: &str) -> String {
    match kind {
        "person" => format!("person/{id}/versions"),
        "event" => format!("calendar/event/{id}/versions"),
        "task" => format!("reminders/task/{id}/versions"),
        "transaction" => format!("money/txn/{id}/versions"),
        "note" => format!("notes/note/{id}/versions"),
        "document" => format!("docs/doc/{id}/versions"),
        "photo" => format!("photos/photo/{id}/versions"),
        "workout" => format!("health/workout/{id}/versions"),
        "locker_item" => format!("locker/item/{id}/versions"),
        _ => route_for_entity(kind, id),
    }
}

fn route_for_container(kind: &str, id: &str) -> String {
    match kind {
        "calendar" => format!("calendar/calendar/{id}"),
        "task_list" => format!("reminders/list/{id}"),
        "list" => format!("people/list/{id}"),
        "notebook" => format!("notes/notebook/{id}"),
        "folder" => format!("docs/folder/{id}"),
        "album" => format!("photos/album/{id}"),
        _ => HOME.to_owned(),
    }
}

pub(super) fn kind_label(kind: &str) -> String {
    match kind {
        "person" => home_words::search_kind_person(EN),
        "event" => home_words::search_kind_event(EN),
        "task" => home_words::search_kind_task(EN),
        "transaction" => home_words::search_kind_transaction(EN),
        "account" | "goal" => words::home_money_tile(EN),
        "note" => home_words::search_kind_note(EN),
        "document" => home_words::search_kind_document(EN),
        "photo" => home_words::search_kind_photo(EN),
        "workout" => home_words::search_kind_workout(EN),
        "metric" => crate::strings::health::search_kind_metric(EN),
        "place" => home_words::app_photos(EN),
        "thread" => home_words::band_chat(EN),
        "locker_item" => words::home_locker_tile(EN),
        "calendar" => home_words::app_calendar(EN),
        "task_list" | "task_filter" => home_words::app_reminders(EN),
        "notebook" => shared::search_kind_notebook(EN),
        "folder" => shared::search_kind_folder(EN),
        "album" => shared::search_kind_album(EN),
        _ => crate::strings::enum_words(kind),
    }
}

#[derive(Default)]
struct Home {
    library_videos: Option<(photo_reads::Stamp, usize)>,
}

/// What an empty card says: `quiet` once the app was used, `teach` before, `refused` when the phone
/// keeps its store from Centraid. `kinds` are the app's items, looked for in Trash.
struct Nothing<'a> {
    kinds: &'a [&'a str],
    quiet: String,
    teach: String,
    refused: String,
}

impl Home {
    /// Home's widgets: one per app (two for Calendar), each stating its face, state and words.
    /// Size, height, order and rows are the fold's ([`widgets::fold`]), never decided here.
    fn widgets(
        &mut self,
        b: &mut Build<'_>,
        live_counts: Option<&BTreeMap<String, usize>>,
        card: Option<wire::RoomBlock>,
    ) -> Vec<wire::RoomBlock> {
        let has = |kind: &str| first::holds_count(live_counts, kind);
        let mut out: Vec<wire::RoomBlock> = card.into_iter().collect();
        let board = vec![
            self.calendar_widget(b, has("event")),
            self.reminders_widget(b, has("task")),
            self.photos_widget(b, live_counts),
            self.money_widget(b, has("transaction") || has("account")),
            self.health_widget(b, live_counts),
            self.people_widget(b, has("person"), live_counts),
            self.locker_widget(b, has("locker_item")),
            self.notes_widget(b, has("note")),
            self.docs_widget(b, live_counts),
        ];
        out.push(blocks::widgets(widgets::fold(board)));
        out
    }

    /// A widget with its identity, mark and tap; the caller fills its state and face.
    fn widget(
        &self,
        b: &mut Build<'_>,
        key: &str,
        app: &str,
        name: String,
        icon: &str,
        handler: Handler,
    ) -> wire::RoomWidget {
        wire::RoomWidget {
            widget_key: key.to_owned(),
            app_key: app.to_owned(),
            name,
            glyph: Some(glyph(icon, app)),
            selector_id: b.sel.on(format!("tile/{key}"), handler),
            ..wire::RoomWidget::default()
        }
    }

    /// A card with nothing to show: why the phone keeps it empty, the quiet line once the app was used
    /// (its store is connected, or Trash holds what it had), or the invitation to a first item.
    fn empty(
        b: &mut Build<'_>,
        mut widget: wire::RoomWidget,
        store: &str,
        nothing: &Nothing<'_>,
    ) -> wire::RoomWidget {
        widget.state = wire::RoomWidgetState::Empty as i32;
        if first::refused(b.door, store) {
            widget.invite.clone_from(&nothing.refused);
            widget.settings = Some(blocks::action(
                &mut b.sel,
                &format!("tile/{store}/settings"),
                &home_words::refused_open_settings(EN),
                "",
                first::settings(store),
            ));
        } else if first::following(b.door, store)
            || nothing.kinds.iter().any(|kind| first::trashed(b, kind))
        {
            return Self::quiet(widget, nothing.quiet.clone());
        } else {
            widget.invite.clone_from(&nothing.teach);
        }
        widget.a11y_label = spoken(&widget.name, &widget.invite);
        widget
    }

    /// A card of an app that holds something, with nothing of it to show now.
    fn quiet(mut widget: wire::RoomWidget, line: String) -> wire::RoomWidget {
        widget.state = wire::RoomWidgetState::Empty as i32;
        widget.holds = true;
        widget.a11y_label = spoken(&widget.name, &line);
        widget.invite = line;
        widget
    }

    /// A widget whose read could not be made: never empty, since nothing was learned.
    fn unknown(&self, mut widget: wire::RoomWidget) -> wire::RoomWidget {
        widget.state = wire::RoomWidgetState::Unknown as i32;
        widget.invite = shared::read_failed(EN);
        widget.a11y_label = spoken(&widget.name, &widget.invite);
        widget
    }

    fn content(
        mut widget: wire::RoomWidget,
        count_label: String,
        said: &str,
        face: wire::room_widget::Face,
    ) -> wire::RoomWidget {
        widget.state = wire::RoomWidgetState::Content as i32;
        widget.holds = true;
        widget.count_label = count_label;
        widget.a11y_label = spoken(&widget.name, said);
        widget.face = Some(face);
        widget
    }

    fn calendar_widget(&self, b: &mut Build<'_>, has: bool) -> wire::RoomWidget {
        let day = b.door.today();
        let handler = Handler::Open(calendar::CALENDAR.to_owned());
        let mut widget = self.widget(
            b,
            "calendar",
            "calendar",
            home_words::app_calendar(EN),
            "Calendar",
            handler,
        );
        let date = crate::kit::civil::dated(EN, &day);
        let Ok(today) = calendar::widget_events(b, &day) else {
            return self.unknown(widget);
        };
        if today.is_empty() && !has {
            // AN EMPTY CALENDAR KEEPS ITS DATE (FirstHome): the weekday and the day, then its invitation.
            widget.face = Some(wire::room_widget::Face::Day(wire::RoomWidgetDay {
                foot: date,
                ..wire::RoomWidgetDay::default()
            }));
            return Self::empty(
                b,
                widget,
                "calendar",
                &Nothing {
                    kinds: &["event"],
                    quiet: home_words::tile_quiet_calendar(EN),
                    teach: home_words::tile_empty_calendar(EN),
                    refused: home_words::tile_calendar_refused(EN),
                },
            );
        }
        // WHAT IS STILL TO COME on the day, or still running: an event over by now is not drawn.
        let now = now_minute_of(&b.door.now_local());
        let mut coming: Vec<calendar::WidgetEvent> = today
            .into_iter()
            .filter(|event| event.all_day || event.ends_minute > now)
            .collect();
        coming.sort_by_key(|event| !event.all_day);
        if coming.is_empty() {
            return match calendar::next_event(b, &day) {
                Ok(next) => Self::next_day(widget, &day, date, next),
                Err(_) => self.unknown(widget),
            };
        }
        let rest = coming.len().saturating_sub(DAY_EVENTS);
        let foot = if rest > 0 {
            fill(
                &home_words::tile_agenda_foot_more(EN),
                &[("day", &date), ("n", &rest.to_string())],
            )
        } else {
            date
        };
        let said = format!(
            "{}, {}",
            crate::kit::civil::long(EN, &day, &day),
            coming[0].title
        );
        let events = coming
            .into_iter()
            .take(DAY_EVENTS)
            .map(|event| wire::RoomWidgetEvent {
                title: event.title,
                span: if event.all_day {
                    shared::all_day(EN)
                } else if event.to.is_empty() {
                    event.from
                } else {
                    format!("{} – {}", event.from, event.to)
                },
                hue_key: event.hue_key,
            })
            .collect();
        Self::content(
            widget,
            String::new(),
            &said,
            wire::room_widget::Face::Day(wire::RoomWidgetDay {
                events,
                foot,
                nothing: String::new(),
            }),
        )
    }

    /// The calendar on a day with nothing left: the next event with its day, or that none is coming.
    fn next_day(
        widget: wire::RoomWidget,
        day: &str,
        date: String,
        next: Option<(String, calendar::WidgetEvent)>,
    ) -> wire::RoomWidget {
        let today = crate::kit::civil::long(EN, day, day);
        let mut face = wire::RoomWidgetDay {
            foot: date,
            ..wire::RoomWidgetDay::default()
        };
        let said = if let Some((on, event)) = next {
            let time = if event.all_day { "" } else { &event.from };
            let when = super::schedule_words::due_label(EN, &on, time, day, false);
            let said = format!("{today}, {when}, {}", event.title);
            face.events.push(wire::RoomWidgetEvent {
                title: event.title,
                span: when,
                hue_key: event.hue_key,
            });
            said
        } else {
            face.nothing = home_words::tile_quiet_calendar(EN);
            format!("{today}, {}", face.nothing)
        };
        Self::content(
            widget,
            String::new(),
            &said,
            wire::room_widget::Face::Day(face),
        )
    }

    fn reminders_widget(&self, b: &mut Build<'_>, has: bool) -> wire::RoomWidget {
        let day = b.door.today();
        let handler = Handler::Open(reminders::REMINDERS.to_owned());
        let widget = self.widget(
            b,
            widgets::REMINDERS,
            "reminders",
            home_words::app_reminders(EN),
            "Check",
            handler,
        );
        let counts = match b.run(
            &task_reads::SMART_COUNTS,
            &reminders::smart_day(b.door, &day),
        ) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(_) => return self.unknown(widget),
        };
        let owed = counts.as_ref().map_or(0, |counts| counts.today);
        if owed == 0 && !has {
            let teach = if b.door.reminders_source() {
                home_words::tile_empty_reminders(EN)
            } else {
                home_words::tile_empty_reminders_by_hand(EN)
            };
            return Self::empty(
                b,
                widget,
                "reminders",
                &Nothing {
                    kinds: &["task"],
                    quiet: home_words::tile_none_reminders(EN),
                    teach,
                    refused: home_words::tile_reminders_refused(EN),
                },
            );
        }
        if owed == 0 {
            let undated = counts.map_or(0, |counts| counts.all - counts.scheduled);
            return match reminders::next_due(b, &day) {
                Ok(next) => Self::nothing_due(widget, next, undated),
                Err(_) => self.unknown(widget),
            };
        }
        let titles = match reminders::today_tasks(b, &day, 0) {
            Ok((rows, _)) => rows.into_iter().take(DUE_TITLES).map(|t| t.title).collect(),
            Err(_) => return self.unknown(widget),
        };
        let count = fill(
            &home_words::tile_reminders_count(EN),
            &[("n", &owed.to_string())],
        );
        let said = format!("{owed} {}", home_words::tile_reminders_due(EN));
        Self::content(
            widget,
            count,
            &said,
            wire::room_widget::Face::Checklist(wire::RoomWidgetChecklist { titles }),
        )
    }

    /// Reminders on a day that owes nothing: what is due next, and how many have no date.
    fn nothing_due(
        widget: wire::RoomWidget,
        next: Option<(String, String)>,
        undated: i64,
    ) -> wire::RoomWidget {
        let mut face = wire::RoomWidgetDay::default();
        let mut said = home_words::tile_reminders_none(EN);
        if let Some((title, when)) = next {
            said = format!("{when}, {title}");
            face.events.push(wire::RoomWidgetEvent {
                title,
                span: when,
                ..wire::RoomWidgetEvent::default()
            });
        } else {
            face.nothing.clone_from(&said);
        }
        if undated > 0 {
            face.foot = home_words::tile_reminders_undated(EN, undated.unsigned_abs());
            said = format!("{said}, {}", face.foot);
        }
        Self::content(
            widget,
            String::new(),
            &said,
            wire::room_widget::Face::Day(face),
        )
    }

    /// A larger library's video shelf already excludes archived, trashed and attached items.
    /// Keep its indexed count across redraws of the same vault revision.
    fn video_count(&mut self, b: &mut Build<'_>) -> Option<usize> {
        b.read(&photo_reads::SHELF_COUNTS.decl);
        let stamp = b.run(&photo_reads::STAMP, &Args::new()).ok()?.rows.pop();
        if let Some((prior, count)) = &self.library_videos
            && stamp.as_ref() == Some(prior)
        {
            return Some(*count);
        }
        let shelf = b
            .run(&photo_reads::SHELF_COUNTS, &Args::new())
            .ok()?
            .rows
            .into_iter()
            .find(|row| row.kind == "video")?;
        let count = usize::try_from(shelf.count).ok()?;
        self.library_videos = stamp.map(|stamp| (stamp, count));
        Some(count)
    }

    fn photos_widget(
        &mut self,
        b: &mut Build<'_>,
        counts: Option<&BTreeMap<String, usize>>,
    ) -> wire::RoomWidget {
        let handler = Handler::Open(PHOTOS.to_owned());
        let mut widget = self.widget(
            b,
            "photos",
            "photos",
            home_words::app_photos(EN),
            "Image",
            handler,
        );
        let Some(total) = library_count(b, counts, "photo") else {
            return self.unknown(widget);
        };
        if !first::holds_count(counts, "photo") {
            return Self::empty(
                b,
                widget,
                "photos",
                &Nothing {
                    kinds: &["photo"],
                    quiet: home_words::tile_none_photos(EN),
                    teach: home_words::tile_empty_photos(EN),
                    refused: home_words::tile_photos_refused(EN),
                },
            );
        }
        if total == 0 {
            return Self::quiet(widget, home_words::tile_none_photos(EN));
        }
        let Ok(newest) = b.run(&photo_reads::LIBRARY_GRID, &Args::new()) else {
            return self.unknown(widget);
        };
        let videos = if newest.next.is_none() {
            newest
                .rows
                .iter()
                .filter(|tile| tile.form == "video")
                .count()
        } else if let Some(count) = self.video_count(b) {
            count
        } else {
            return self.unknown(widget);
        };
        let (ids, caption) = match self.on_this_day(b) {
            Some((day, ids)) => {
                widget.selector_id = b.sel.rebind(
                    "tile/photos",
                    Handler::Open(format!("{}{day}", super::photos::on_this_day::ROUTE)),
                );
                (
                    ids,
                    fill(
                        &home_words::tile_photos_this_day(EN),
                        &[("year", &day[..4])],
                    ),
                )
            }
            None => (
                newest
                    .rows
                    .into_iter()
                    .take(PHOTO_CELLS)
                    .map(|photo| (photo.id, photo.title))
                    .collect(),
                String::new(),
            ),
        };
        let held = pictures_held(b.door, ids.iter().map(|(id, _)| id.as_str()));
        let thumbs = ids
            .into_iter()
            .map(|(id, title)| wire::RoomThumb {
                r#ref: id,
                alt: title,
                hue_key: "photos".to_owned(),
                ..Default::default()
            })
            .collect();
        let counted = super::photos::gallery::counted(total, videos);
        let said = if caption.is_empty() {
            counted
        } else {
            format!("{caption}, {counted}")
        };
        Self::content(
            widget,
            total.to_string(),
            &said,
            wire::room_widget::Face::Mosaic(wire::RoomWidgetMosaic {
                thumbs,
                caption,
                pictures: held.into_iter().map(|held| held as i32).collect(),
                ..wire::RoomWidgetMosaic::default()
            }),
        )
    }

    /// The newest year before this one with photographs taken on today's date, among the newest
    /// page of the library: its year and up to [`PHOTO_CELLS`] of them.
    fn on_this_day(&self, b: &mut Build<'_>) -> Option<(String, Vec<(String, String)>)> {
        const DAY_MS: i64 = 86_400_000;
        let today = b.door.today();
        let this_year: i32 = today.get(..4)?.parse().ok()?;
        let month_day = today.get(5..10)?.to_owned();
        for year in (this_year - ON_THIS_DAY_YEARS..this_year).rev() {
            let day = format!("{year}-{month_day}");
            let Some(epoch_day) = crate::kit::civil::epoch_day_of(&day) else {
                continue;
            };
            let args = Args::new()
                .int("from", (epoch_day - 1) * DAY_MS)
                .int("to", (epoch_day + 2) * DAY_MS);
            let page = b.run(&photo_reads::TAKEN_BETWEEN, &args).ok()?;
            let found: Vec<(String, String)> = page
                .rows
                .into_iter()
                .filter(|photo| {
                    photo.taken_at.as_deref().is_some_and(|taken| {
                        let local = super::photos::taken_wall(b.door, taken, photo.offset_min);
                        local.get(..10) == Some(&day)
                    })
                })
                .take(PHOTO_CELLS)
                .map(|photo| (photo.id, photo.title))
                .collect();
            if !found.is_empty() {
                return Some((day, found));
            }
        }
        None
    }

    fn money_widget(&self, b: &mut Build<'_>, has: bool) -> wire::RoomWidget {
        let widget = self.widget(
            b,
            "money",
            "money",
            words::home_money_tile(EN),
            "Coin",
            Handler::Open(money::MONEY.to_owned()),
        );
        if !has {
            let teach = crate::strings::money::more_import_csv(EN);
            return Self::empty(
                b,
                widget,
                "money",
                &Nothing {
                    kinds: &["transaction", "account"],
                    quiet: home_words::tile_quiet_money(EN),
                    refused: teach.clone(),
                    teach,
                },
            );
        }
        match money::month_spend(b) {
            Ok(spent) => {
                let Some((figure, others)) = spent.split_first() else {
                    return Self::quiet(widget, home_words::tile_quiet_money(EN));
                };
                let caption = if others.is_empty() {
                    home_words::tile_money_caption(EN)
                } else {
                    fill(
                        &home_words::tile_money_caption_more(EN),
                        &[("others", &others.join(", "))],
                    )
                };
                let said = format!("{figure} {caption}");
                Self::content(
                    widget,
                    String::new(),
                    &said,
                    wire::room_widget::Face::Glance(wire::RoomWidgetGlance {
                        figure: figure.clone(),
                        caption,
                    }),
                )
            }
            Err(_) => self.unknown(widget),
        }
    }

    fn health_widget(
        &self,
        b: &mut Build<'_>,
        live_counts: Option<&BTreeMap<String, usize>>,
    ) -> wire::RoomWidget {
        let handler = Handler::Open(HEALTH.to_owned());
        let widget = self.widget(
            b,
            "health",
            "health",
            words::home_health_tile(EN),
            "Heart",
            handler,
        );
        let day = b.door.today();
        let owner = health::owner_id(b).ok();
        let steps = owner.as_deref().and_then(|owner| {
            b.run(
                &health_reads::DAY_TOTALS,
                &Args::new().text("person", owner).day("day", &day),
            )
            .ok()
            .and_then(|answer| answer.rows.into_iter().find(|row| row.metric == "steps"))
        });
        let mut glance = steps
            .map(|row| {
                (
                    crate::kit::quantity::grouped(crate::kit::quantity::round(row.value)),
                    crate::strings::quantity::unit_steps(EN),
                )
            })
            .or_else(|| health::newest_reading(b, owner.as_deref()?));
        let has_workout = first::holds_count(live_counts, "workout");
        if glance.is_none() && has_workout {
            let Some((from, to)) = super::around::day_bounds(b, &day) else {
                return self.unknown(widget);
            };
            let args = Args::new().int("from_iso", from).int("to_iso", to);
            let Ok(workouts) = b.run(&health_reads::WORKOUTS_IN_RANGE, &args) else {
                return self.unknown(widget);
            };
            if let Some(workout) = workouts.rows.into_iter().next() {
                let Some(start) = b.door.wall_time(&workout.starts) else {
                    return self.unknown(widget);
                };
                glance = Some((b.door.clock_at(&start), workout.type_title));
            }
        }
        let (figure, caption) = glance.unwrap_or_default();
        if figure.is_empty() && !has_workout && !first::holds_count(live_counts, "reading") {
            let teach = health::connect_label(b.door);
            return Self::empty(
                b,
                widget,
                "health",
                &Nothing {
                    kinds: &["workout", "reading"],
                    quiet: home_words::tile_quiet_health(EN),
                    refused: teach.clone(),
                    teach,
                },
            );
        }
        if figure.is_empty() {
            return Self::quiet(widget, home_words::tile_quiet_health(EN));
        }
        let said = format!("{figure} {caption}");
        Self::content(
            widget,
            String::new(),
            &said,
            wire::room_widget::Face::Glance(wire::RoomWidgetGlance { figure, caption }),
        )
    }

    fn people_widget(
        &self,
        b: &mut Build<'_>,
        has: bool,
        live_counts: Option<&BTreeMap<String, usize>>,
    ) -> wire::RoomWidget {
        let handler = Handler::Open(people::PEOPLE.to_owned());
        let widget = self.widget(
            b,
            "people",
            "people",
            words::home_people_tile(EN),
            "User",
            handler,
        );
        let Some(counts) = live_counts else {
            return self.unknown(widget);
        };
        if !has {
            return Self::empty(
                b,
                widget,
                "people",
                &Nothing {
                    kinds: &["person"],
                    quiet: home_words::tile_none_people(EN),
                    teach: home_words::tile_empty_people(EN),
                    refused: home_words::tile_contacts_refused(EN),
                },
            );
        }
        let total = counts.get("person").copied().unwrap_or_default();
        let Some(due) = people::reconnect_count(b) else {
            return self.unknown(widget);
        };
        if due > 0 {
            let caption = home_words::tile_people_reconnect(EN);
            let said = format!("{due} {caption}");
            return Self::content(
                widget,
                total.to_string(),
                &said,
                wire::room_widget::Face::Glance(wire::RoomWidgetGlance {
                    figure: due.to_string(),
                    caption,
                }),
            );
        }
        let caption = counted_noun(
            total,
            home_words::tile_people_count_one(EN),
            home_words::tile_people_count_many(EN),
        );
        let said = format!("{total} {caption}");
        Self::content(
            widget,
            total.to_string(),
            &said,
            wire::room_widget::Face::Glance(wire::RoomWidgetGlance {
                figure: total.to_string(),
                caption,
            }),
        )
    }

    fn locker_widget(&self, b: &mut Build<'_>, has: bool) -> wire::RoomWidget {
        let widget = self.widget(
            b,
            "locker",
            "locker",
            words::home_locker_tile(EN),
            "Lock",
            Handler::Open(LOCKER.to_owned()),
        );
        if !has {
            let teach = home_words::tile_empty_locker(EN);
            return Self::empty(
                b,
                widget,
                "locker",
                &Nothing {
                    kinds: &["locker_item"],
                    quiet: home_words::tile_none_locker(EN),
                    refused: teach.clone(),
                    teach,
                },
            );
        }
        // HOW MANY AND WHETHER IT IS OPEN, never an item: a launcher says nothing a locked Locker holds.
        let figure = home_words::tile_locker_locked(EN);
        let said = figure.clone();
        Self::content(
            widget,
            String::new(),
            &said,
            wire::room_widget::Face::Glance(wire::RoomWidgetGlance {
                figure,
                caption: String::new(),
            }),
        )
    }

    fn notes_widget(&self, b: &mut Build<'_>, has: bool) -> wire::RoomWidget {
        let widget = self.widget(
            b,
            "notes",
            "notes",
            words::home_notes_tile(EN),
            "Journal",
            Handler::Open(NOTES.to_owned()),
        );
        let Ok(newest) = b.run(&note_reads::NEWEST_OWN, &Args::new()) else {
            return self.unknown(widget);
        };
        let Some(first) = newest.rows.into_iter().next() else {
            if has {
                return Self::quiet(widget, home_words::tile_none_notes(EN));
            }
            let teach = home_words::tile_empty_notes(EN);
            return Self::empty(
                b,
                widget,
                "notes",
                &Nothing {
                    kinds: &["note"],
                    quiet: home_words::tile_none_notes(EN),
                    refused: teach.clone(),
                    teach,
                },
            );
        };
        let Some(total) = notes::own_count(b) else {
            return self.unknown(widget);
        };
        let meta = fill(
            &home_words::tile_notes_edited_on(EN),
            &[("day", &super::said::day_in_line(EN, b.door, &first.at))],
        );
        let noun = counted_noun(
            total,
            home_words::tile_notes_count_one(EN),
            home_words::tile_notes_count_many(EN),
        );
        Self::content(
            widget,
            total.to_string(),
            &format!("{total} {noun}"),
            wire::room_widget::Face::Line(wire::RoomWidgetLine {
                title: first.title,
                meta,
            }),
        )
    }

    fn docs_widget(
        &self,
        b: &mut Build<'_>,
        counts: Option<&BTreeMap<String, usize>>,
    ) -> wire::RoomWidget {
        let widget = self.widget(
            b,
            "docs",
            "docs",
            words::home_docs_tile(EN),
            "FileText",
            Handler::Open(DOCS.to_owned()),
        );
        let Some(total) = library_count(b, counts, "document") else {
            return self.unknown(widget);
        };
        if !first::holds_count(counts, "document") {
            let teach = home_words::tile_empty_docs(EN);
            return Self::empty(
                b,
                widget,
                "docs",
                &Nothing {
                    kinds: &["document"],
                    quiet: home_words::tile_none_docs(EN),
                    refused: teach.clone(),
                    teach,
                },
            );
        }
        if total == 0 {
            return Self::quiet(widget, home_words::tile_none_docs(EN));
        }
        let Ok(newest) = b.run(
            &doc_reads::LIBRARY,
            &Args::new().int("since", 0).text("mt", "").text("label", ""),
        ) else {
            return self.unknown(widget);
        };
        let Some(first) = newest.rows.first() else {
            return self.unknown(widget);
        };
        let noun = counted_noun(
            total,
            home_words::tile_docs_count_one(EN),
            home_words::tile_docs_count_many(EN),
        );
        Self::content(
            widget,
            total.to_string(),
            &format!("{total} {noun}"),
            wire::room_widget::Face::Line(wire::RoomWidgetLine {
                title: super::doc_kind::name_of(&first.title).to_owned(),
                meta: fill(
                    &crate::strings::docs::fact_changed(EN),
                    &[("day", &super::said::day_in_line(EN, b.door, &first.at))],
                ),
            }),
        )
    }
}

fn library_count(
    b: &mut Build<'_>,
    counts: Option<&BTreeMap<String, usize>>,
    kind: &str,
) -> Option<usize> {
    let total = counts?.get(kind).copied().unwrap_or_default();
    if total == 0 {
        return Some(0);
    }
    let hidden = b
        .run(
            &entity_reads::OUTSIDE_LIBRARY,
            &Args::new().text("kind", kind),
        )
        .ok()?
        .rows
        .into_iter()
        .next()?;
    total.checked_sub(usize::try_from(hidden).ok()?)
}

/// Where the vault stands, said under its name: the words, their tone and the one verb.
fn backup_status(line: Option<&shell::Line>) -> (String, wire::RoomTone, String) {
    let none = (String::new(), wire::RoomTone::Neutral, String::new());
    let Some((line, reading, now)) = line else {
        return none;
    };
    if !reading.destinations.is_empty() || reading.record_damaged {
        let tone = status_tone(line.tone, reading.restoring.as_ref());
        return (line.status.clone(), tone, String::new());
    }
    let stopped = crate::backup::line::kept_copy(reading).is_some();
    if stopped || crate::backup::line::pair_owed(reading, *now) {
        (
            if stopped {
                line.status.clone()
            } else {
                home_words::home_backup_unpaired_status(EN)
            },
            wire::RoomTone::Seam,
            home_words::home_backup_unpaired_action(EN),
        )
    } else {
        none
    }
}

/// A calm line is green only when the backup is settled: a restore still bringing photos back is not.
fn status_tone(tone: i32, restoring: Option<&wire::RestoreProgress>) -> wire::RoomTone {
    let calm = shell::tone_of(tone);
    let under_way =
        restoring.is_some_and(|r| crate::backup::line::restore_sentence(EN, r).is_some());
    if calm == wire::RoomTone::Neutral && under_way {
        wire::RoomTone::Pending
    } else {
        calm
    }
}

/// The day's full name, "Wednesday", or empty for a day that does not parse.
/// What of each photo is on this phone, in the order asked: unknown (unspecified) when the core
/// could not be asked.
fn pictures_held<'a>(
    door: &dyn super::door::Door,
    ids: impl Iterator<Item = &'a str>,
) -> Vec<wire::RoomThumbPicture> {
    let refs: Vec<wire::ContentRef> = ids
        .map(|id| wire::ContentRef {
            content_id: id.to_owned(),
            owner_type: "photo".to_owned(),
            owner_id: id.to_owned(),
            picture: true,
            tile: false,
        })
        .collect();
    if refs.is_empty() {
        return Vec::new();
    }
    let request = wire::Request {
        kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
            refs,
        })),
    };
    let Ok(response) = door.call(&request) else {
        return Vec::new();
    };
    let Some(wire::response::Kind::ContentUrls(answer)) = response.kind else {
        return Vec::new();
    };
    answer
        .urls
        .iter()
        .map(|url| {
            let held = url.path.as_deref().is_some_and(|path| !path.is_empty())
                || url.source() == wire::ContentSource::OsLibrary;
            match (held, url.stand_in.is_empty()) {
                (false, _) => wire::RoomThumbPicture::Absent,
                (true, false) => wire::RoomThumbPicture::StandIn,
                (true, true) => wire::RoomThumbPicture::Whole,
            }
        })
        .collect()
}

/// The noun for `count`: singular only at exactly one.
fn counted_noun(count: usize, one: String, many: String) -> String {
    if count == 1 { one } else { many }
}

/// What a screen reader says for a widget: "Open Photos, 812 photos".
fn spoken(name: &str, said: &str) -> String {
    let open = fill(&home_words::open_app(EN), &[("name", name)]);
    if said.is_empty() {
        open
    } else {
        format!("{open}, {said}")
    }
}

/// The shell's places, as the band at the foot of Home and of Chat draws them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellTab {
    Home,
    Chat,
}

/// The band with Home, Chat and Backup, `selected` lit. Home's carries the search key; Chat's does not.
pub(super) fn shell_band(sel: &mut super::selector::Sel, selected: ShellTab) -> wire::RoomBand {
    let tabs = vec![
        frame::tab(
            sel,
            "tab/home",
            &home_words::band_home(EN),
            "Home",
            selected == ShellTab::Home,
        ),
        frame::tab(
            sel,
            "tab/chat",
            &home_words::band_chat(EN),
            "Star4",
            selected == ShellTab::Chat,
        ),
        frame::tab(
            sel,
            "tab/backup",
            &home_words::band_backup(EN),
            "Backup",
            false,
        ),
    ];
    let search = (selected == ShellTab::Home).then_some(Handler::SearchOpen);
    frame::band(tabs, None, search, sel)
}

impl RoomScreen for Home {
    fn key(&self) -> String {
        HOME.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.watch(&BACKUP_TABLES);
        // A follow pass announces itself as `follow`, not by the tables it filled, and the
        // store tiles must redraw when one lands.
        b.watch(&[
            "entity",
            super::follow::WATCH,
            centraid_core::vaults::SHELF_TABLE,
        ]);
        if !b.door.founded() {
            if b.door.opening() {
                return room(wire::RoomKind::Home, HOME).loading().build();
            }
            return first::welcome(b);
        }
        let live_counts = if b.ui.search_open() {
            None
        } else {
            first::counts(b)
        };
        let info = b
            .run(&entity_reads::VAULT_INFO, &Args::new())
            .ok()
            .and_then(|a| a.rows.into_iter().next());
        let day_one = first::day_one(info.as_ref().map(|v| v.started), live_counts.as_ref());
        let setting_up = setup::under_way(b.door);
        if !b.ui.search_open() && !first::welcomed(b.door) && (day_one || setting_up) {
            return first::welcome(b);
        }
        if !b.ui.search_open() && setting_up {
            return setup::connect(b);
        }
        let vault_title = info
            .map(|v| v.name)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| words::home_title(EN));

        let line = (!b.ui.search_open())
            .then(|| shell::the_line(b.door).ok())
            .flatten();
        let setup_state =
            (!b.ui.search_open()).then(|| setup::read(b, live_counts.as_ref(), line.as_ref()));
        let landed_selector_id = setup_state
            .as_ref()
            .map(|state| setup::landed_selector(b, state))
            .unwrap_or_default();
        let card = setup_state
            .as_ref()
            .filter(|_| day_one)
            .and_then(|state| setup::card(b, state));
        let (status, status_tone, status_verb) = backup_status(line.as_ref());
        if let Some(line) = line.filter(|line| shell::tells_ago(&status, line)) {
            b.clock(move |door, room| {
                let line = shell::line_now(door, line.1.clone());
                if let Some(lockup) = room.header.as_mut().and_then(|h| h.lockup.as_mut()) {
                    let (status, tone, verb) = backup_status(Some(&line));
                    lockup.status = status;
                    lockup.status_tone = tone as i32;
                    lockup.status_verb = verb;
                }
            });
        }
        let mut lockup = wire::RoomLockup {
            status_selector_id: if status.is_empty() {
                String::new()
            } else {
                b.sel
                    .on("home/status", Handler::Tag(OPEN_BACKUP.to_owned()))
            },
            status,
            status_tone: status_tone as i32,
            status_verb,
            landed_selector_id,
            ..wire::RoomLockup::default()
        };
        if let Some(state) = &setup_state {
            setup::lockup(b, state, &mut lockup);
        }

        let band = shell_band(&mut b.sel, ShellTab::Home);

        let search_slot =
            super::frame::search_slot(&mut b.sel, b.ui, &home_words::home_search_placeholder(EN));

        let term = b.ui.search_term().trim().to_owned();
        let mut search_failure = None;
        if b.ui.search_open() {
            // Home's FTS results derive from entity/item text; a write must invalidate every
            // cached page before the rebuilt room is shown.
            b.watch(&centraid_vault::model::HOST_TABLES);
        }
        let blocks_out = if b.ui.search_open() && !term.is_empty() {
            if let Err(sentence) = super::search_view::load_home(b.ui, b.door, &term) {
                search_failure = Some(sentence);
            }
            let content = super::search_view::everywhere(b);
            if content.is_empty() && !b.ui.search_pending && !b.ui.search_indexing {
                vec![blocks::no_match("", &term)]
            } else {
                content
            }
        } else if b.ui.search_open() {
            Vec::new()
        } else {
            self.widgets(b, live_counts.as_ref(), card)
        };

        let builder = if b.ui.search_open() {
            room(wire::RoomKind::Home, HOME)
                .title(&shared::kit_search(EN))
                .subtitle(&home_words::search_scope_all(EN))
        } else {
            room(wire::RoomKind::Home, HOME)
                .title(&vault_title)
                .lockup(lockup)
                .key(
                    &mut b.sel,
                    "tile/settings",
                    wire::RoomKeyRole::Tool,
                    "Settings",
                    &settings_words::settings_title(EN),
                    Handler::Open(SETTINGS.to_owned()),
                )
                .key(
                    &mut b.sel,
                    super::home_add::HOME_ADD,
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &home_words::add_title(EN),
                    Handler::Open(super::home_add::HOME_ADD.to_owned()),
                )
        };
        let builder = builder.band(band);
        let mut built = if let Some(sentence) = search_failure.as_deref() {
            builder
                .failed(&mut b.sel, sentence, &shared::kit_retry(EN))
                .build()
        } else {
            builder.ready(blocks_out).build()
        };
        built.search = Some(search_slot);
        built
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "tab:tab/backup" | "tab/backup" | OPEN_BACKUP => shell::open_backup(),
            "tab:tab/chat" | "tab/chat" => Outcome::push(CHAT),
            first::START | first::RESTORE => first::welcome_on(e.door, tag).unwrap_or_default(),
            setup::CONNECTED_TAG => setup::connected(e.door, false),
            setup::SKIP_TAG => setup::connected(e.door, true),
            setup::WELCOME_TAG => setup::back_to_welcome(e.door),
            setup::LANDED_TAG => {
                setup::land(e.door);
                Outcome::default()
            }
            tag if tag.starts_with("go:") => Outcome::push(&tag["go:".len()..]),
            _ => Outcome::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::door::{Done, Door, Refused};
    use crate::room::selector::Act;
    use std::sync::Mutex;

    struct Core {
        urls: Option<Vec<wire::ContentUrl>>,
        asked: Mutex<Vec<wire::ContentRef>>,
    }

    impl Door for Core {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _act: &Act) -> Result<Done, Refused> {
            unreachable!("asking what is on the phone does not act")
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!("asking what is on the phone does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
            let Some(wire::request::Kind::ContentUrls(asked)) = &request.kind else {
                unreachable!("only content urls are asked");
            };
            self.asked.lock().unwrap().extend(asked.refs.clone());
            let urls = self
                .urls
                .clone()
                .ok_or_else(|| Refused("no core".to_owned()))?;
            Ok(wire::Response {
                kind: Some(wire::response::Kind::ContentUrls(wire::ContentUrls {
                    urls,
                })),
            })
        }
    }

    fn url(path: Option<&str>, stand_in: &str) -> wire::ContentUrl {
        wire::ContentUrl {
            path: path.map(str::to_owned),
            stand_in: stand_in.to_owned(),
            source: wire::ContentSource::Store as i32,
            ..Default::default()
        }
    }

    #[test]
    fn home_says_backups_stopped_once_the_backup_device_was_forgotten() {
        let said = |last_ack_ms| {
            let reading = crate::backup::reading::Reading::from_wire(&wire::BackupStatusResponse {
                forgotten: Some(wire::ForgottenGateway {
                    label: "Study computer".to_owned(),
                    last_ack_ms,
                }),
                ..Default::default()
            });
            let line = crate::backup::line::line(EN, Some(&reading), false, false, 2_000);
            backup_status(Some(&(line, reading, 2_000)))
        };
        assert_eq!(
            said(Some(1_000)),
            (
                "Not backing up".to_owned(),
                wire::RoomTone::Seam,
                "Pair".to_owned()
            )
        );
        assert_eq!(said(None).0, "", "nothing was ever backed up there");
    }

    #[test]
    fn home_is_not_green_while_a_restore_still_brings_photos_back() {
        use wire::backup_line::Tone;
        let under_way = wire::RestoreProgress {
            previews_back: 312,
            previews_total: 1_240,
            ..Default::default()
        };
        let done = wire::RestoreProgress::default();
        let quiet = Tone::Quiet as i32;
        assert_eq!(
            status_tone(quiet, Some(&under_way)),
            wire::RoomTone::Pending
        );
        assert_eq!(status_tone(quiet, Some(&done)), wire::RoomTone::Neutral);
        assert_eq!(status_tone(quiet, None), wire::RoomTone::Neutral);
        assert_eq!(
            status_tone(Tone::Urgent as i32, Some(&under_way)),
            wire::RoomTone::Warning
        );
    }

    #[test]
    fn a_strip_says_what_of_each_photo_is_on_the_phone() {
        let core = Core {
            urls: Some(vec![
                url(None, ""),
                url(Some("/store/preview"), "preview"),
                url(Some("/store/original"), ""),
            ]),
            asked: Mutex::new(Vec::new()),
        };
        let held = pictures_held(&core, ["a", "b", "c"].into_iter());
        assert_eq!(
            held,
            [
                wire::RoomThumbPicture::Absent,
                wire::RoomThumbPicture::StandIn,
                wire::RoomThumbPicture::Whole,
            ]
        );
        let asked = core.asked.lock().unwrap();
        assert_eq!(
            asked
                .iter()
                .map(|r| r.owner_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(asked.iter().all(|r| r.picture && !r.tile));
    }

    #[test]
    fn a_core_that_cannot_be_asked_leaves_every_photo_unsaid() {
        let core = Core {
            urls: None,
            asked: Mutex::new(Vec::new()),
        };
        assert!(pictures_held(&core, ["a"].into_iter()).is_empty());
        assert!(pictures_held(&core, std::iter::empty()).is_empty());
    }
}
