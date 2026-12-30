//! Home, Settings, and Backup system rooms. Backup status comes from the core, while Settings
//! preferences are stored on the device under the registered `settings.*` keys.

use centraid_api_proto::core_v1 as wire;
use serde_json::{Value, json};

use crate::custody::secrets::VaultSecrets;

use super::blocks;
use super::form;

use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use crate::backup::{line, reading};
use crate::strings::{Locale, fill, home as home_words, room as words, settings as settings_words};

pub const HOME: &str = "home";
pub const SETTINGS: &str = "settings";
pub const SETTINGS_DETAILS: &str = "settings/details";

const EN: Locale = Locale::En;

const BACKUP_TABLES: [&str; 1] = ["backup"];

pub const APPEARANCE_KEY: &str = "settings.appearance";
pub const LAUNCHER_KEY: &str = "settings.app-icon";
const LAUNCHER_TAG: &str = "launcher";
/// The alternate app icons, in the order the row lists them; the first is the one the app ships with.
const LAUNCHERS: [&str; 3] = ["light", "dark", "mono"];
pub const UNITS_KEY: &str = "settings.units";
pub const DETAILS_KEY: &str = "settings.details";
pub const LOCKER_LOCK_KEY: &str = "settings.locker-lock";

/// How long Locker keeps its key after Centraid goes to the background, in milliseconds: nothing
/// by default, a minute when the member chose it.
#[must_use]
pub fn locker_lock_delay_ms(door: &dyn super::door::Door) -> i64 {
    if stored_door(door, LOCKER_LOCK_KEY, "now") == "minute" {
        60_000
    } else {
        0
    }
}

#[must_use]
pub fn registry() -> Registry {
    registry_with(&VaultSecrets::new())
}

#[must_use]
pub fn registry_with(secrets: &VaultSecrets) -> Registry {
    let secrets = secrets.clone();
    Registry::new()
        .exact(SETTINGS, move || {
            Box::new(Settings {
                secrets: secrets.clone(),
            })
        })
        .exact(SETTINGS_DETAILS, || Box::new(ShowDetails))
        .merge(super::follow::registry())
        .merge(super::people::registry())
        .merge(super::money::registry())
        .merge(super::calendar::registry())
        .merge(super::reminders::registry())
        .merge(super::notes::registry())
        .merge(super::tags::registry())
        .merge(super::pdf::registry())
        .merge(super::docs::registry())
        .merge(super::photos::registry())
        .merge(super::health::registry())
        .merge(super::locker::registry())
        .merge(super::fill::registry())
        .merge(super::organize::registry())
        .merge(super::naming::registry())
        .merge(super::person_links::registry())
        .merge(super::around::registry())
        .merge(super::chat::registry())
        .merge(super::trash::registry())
        .merge(super::home::registry())
        .merge(super::home_add::registry())
        .merge(super::setup::registry())
        .merge(super::member_widgets::registry())
        .merge(super::snooze::registry())
}

fn on_ios(door: &dyn super::door::Door) -> bool {
    door.platform() == "ios"
}

fn stored(build: &Build<'_>, key: &str, default: &str) -> String {
    stored_door(build.door, key, default)
}

fn stored_door(door: &dyn super::door::Door, key: &str, default: &str) -> String {
    door.device_get(key)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get("value")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| default.to_owned())
}

pub(super) fn status_of(
    door: &dyn super::door::Door,
) -> Result<wire::BackupStatusResponse, String> {
    let response = door
        .call(&wire::Request {
            kind: Some(wire::request::Kind::BackupStatus(
                wire::BackupStatusRequest {},
            )),
        })
        .map_err(|_| words::backup_not_ready(EN))?;
    match response.kind {
        Some(wire::response::Kind::BackupStatus(status)) => Ok(status),
        _ => Err(words::backup_not_ready(EN)),
    }
}

pub(super) type Line = (wire::BackupLine, reading::Reading, i64);

pub(super) fn the_line(door: &dyn super::door::Door) -> Result<Line, String> {
    let status = status_of(door)?;
    Ok(line_now(door, reading::Reading::from_wire(&status)))
}

/// The line `reading` makes now.
pub(super) fn line_now(door: &dyn super::door::Door, reading: reading::Reading) -> Line {
    let now = door.now_ms();
    (
        line::line(EN, Some(&reading), reading.frozen, false, now),
        reading,
        now,
    )
}

/// Whether `said` tells how long ago the last backup was.
pub(super) fn tells_ago(said: &str, (_, reading, now): &Line) -> bool {
    reading
        .last_ack_ms
        .is_some_and(|at| said.contains(&line::ago(EN, at, *now)))
}

/// Import progress or a read failure. Only a library with pending imports tracks ledger changes.
pub(super) fn photos_coming(b: &mut Build<'_>) -> (Option<String>, bool) {
    let Ok(status) = status_of(b.door) else {
        return (None, false);
    };
    let reading = reading::Reading::from_wire(&status);
    let pending = reading.discovery_pending > reading.discovery_unreadable;
    let sentence = line::photos_coming(EN, &reading);
    if pending || sentence.is_some() {
        b.watch(&BACKUP_TABLES);
    }
    (sentence, pending)
}

pub(super) fn tone_of(tone: i32) -> wire::RoomTone {
    match wire::backup_line::Tone::try_from(tone) {
        Ok(wire::backup_line::Tone::Urgent) => wire::RoomTone::Warning,
        Ok(wire::backup_line::Tone::Attention) => wire::RoomTone::Seam,
        _ => wire::RoomTone::Neutral,
    }
}

const BACKUP_ROW: &str = "row/backup";
const CHOICE_WORD_MAX: usize = 12;
const CHOICE_SEGMENTS_MAX: usize = 3;

fn choice_needs_menu(options: &[(&str, String)]) -> bool {
    options.len() > CHOICE_SEGMENTS_MAX
        || options
            .iter()
            .any(|(_, text)| text.chars().count() > CHOICE_WORD_MAX)
}

fn choice_row(
    b: &mut Build<'_>,
    id: &str,
    label: &str,
    mark: Option<wire::RoomMark>,
    options: &[(&str, String)],
    selected: &str,
) -> wire::RoomBlock {
    let (label, style) = if mark.is_some() || choice_needs_menu(options) {
        (label, wire::RoomChoiceStyle::Menu)
    } else {
        ("", wire::RoomChoiceStyle::Segmented)
    };
    let options = options
        .iter()
        .map(|(value, text)| blocks::option(value, text, *value == selected))
        .collect();
    let mut choice = blocks::choice(
        &mut b.sel,
        &format!("choice/{id}"),
        label,
        style,
        false,
        options,
        id,
    );
    choice.mark = mark;
    choice.carded = style == wire::RoomChoiceStyle::Segmented;
    blocks::choice_block(choice)
}

struct Settings {
    secrets: VaultSecrets,
}

impl RoomScreen for Settings {
    fn key(&self) -> String {
        SETTINGS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.watch(&BACKUP_TABLES);
        let appearance = stored(b, APPEARANCE_KEY, "system");
        let units = stored(b, UNITS_KEY, "phone");
        let details = stored(b, DETAILS_KEY, "on");
        let locker_lock = stored(b, LOCKER_LOCK_KEY, "now");

        let appearance_block = choice_row(
            b,
            "appearance",
            &settings_words::settings_appearance(EN),
            None,
            &[
                ("system", settings_words::settings_appearance_system(EN)),
                ("light", settings_words::settings_appearance_light(EN)),
                ("dark", settings_words::settings_appearance_dark(EN)),
            ],
            &appearance,
        );
        let launcher_section = if on_ios(b.door) {
            let chosen = stored(b, LAUNCHER_KEY, LAUNCHERS[0]);
            let row = choice_row(
                b,
                LAUNCHER_TAG,
                &settings_words::settings_launcher(EN),
                None,
                &[
                    (LAUNCHERS[0], settings_words::settings_appearance_light(EN)),
                    (LAUNCHERS[1], settings_words::settings_appearance_dark(EN)),
                    (LAUNCHERS[2], settings_words::settings_launcher_mono(EN)),
                ],
                &chosen,
            );
            Some(
                blocks::section(
                    &mut b.sel,
                    "section/launcher",
                    &settings_words::settings_launcher(EN),
                )
                .style(wire::RoomSectionStyle::Eyebrow)
                .block(row)
                .block(blocks::footnote(&settings_words::settings_launcher_note(
                    EN,
                )))
                .into_block(),
            )
        } else {
            None
        };
        let units_block = choice_row(
            b,
            "units",
            &settings_words::settings_units(EN),
            None,
            &[
                ("phone", settings_words::settings_units_phone(EN)),
                ("metric", settings_words::settings_units_metric(EN)),
                ("imperial", settings_words::settings_units_imperial(EN)),
            ],
            &units,
        );
        let locker_lock_options = [
            ("now", settings_words::settings_locker_lock_now(EN)),
            ("minute", settings_words::settings_locker_lock_minute(EN)),
        ];
        let locker_lock_title = settings_words::settings_locker_lock(EN);
        let locker_lock_block = choice_row(
            b,
            "locker-lock",
            &locker_lock_title,
            Some(blocks::glyph_mark("Lock", "app.locker")),
            &locker_lock_options,
            &locker_lock,
        );
        let details_value = if details == "off" {
            settings_words::settings_details_off(EN)
        } else {
            settings_words::settings_details_on(EN)
        };
        let details_row = blocks::row(
            &mut b.sel,
            "row/details",
            &settings_words::settings_details(EN),
            Handler::Open(SETTINGS_DETAILS.to_owned()),
        )
        .mark(blocks::glyph_mark("Bell", "graphite"))
        .chevron()
        .trailing(&details_value, wire::RoomTone::Unspecified)
        .into_block();
        let backup_line = the_line(b.door).ok();
        let backup_meta = backup_line
            .as_ref()
            .map(|(line, ..)| line.sentence.clone())
            .unwrap_or_default();
        if let Some(line) = backup_line.filter(|line| tells_ago(&backup_meta, line)) {
            b.clock(move |door, room| {
                let (line, ..) = line_now(door, line.1.clone());
                if let Some(row) = blocks::row_of(room, BACKUP_ROW) {
                    row.meta = line.sentence;
                }
            });
        }
        let backup_row = blocks::row(
            &mut b.sel,
            BACKUP_ROW,
            &settings_words::settings_backup(EN),
            Handler::Tag(OPEN_BACKUP.to_owned()),
        )
        .meta(&backup_meta)
        .mark(blocks::glyph_mark("Backup", "graphite"))
        .chevron()
        .into_block();
        let fill_row = blocks::row(
            &mut b.sel,
            "row/locker-fill",
            &crate::strings::locker::fill_on_title(EN),
            Handler::Open(super::fill::TURN_ON.to_owned()),
        )
        .mark(blocks::glyph_mark("Key", "app.locker"))
        .chevron()
        .into_block();
        let restore_row = blocks::row(
            &mut b.sel,
            "row/restore",
            &settings_words::settings_restore(EN),
            Handler::Tag(OPEN_RESTORE.to_owned()),
        )
        .mark(blocks::glyph_mark("Download", "graphite"))
        .chevron()
        .into_block();
        let setup_row = blocks::row(
            &mut b.sel,
            "row/setup",
            &home_words::courtyard_title(EN),
            Handler::Open(super::setup::COURTYARD.to_owned()),
        )
        .mark(blocks::glyph_mark("Sliders", "graphite"))
        .chevron()
        .into_block();
        let widgets_row = blocks::row(
            &mut b.sel,
            "row/widgets",
            &settings_words::settings_widgets(EN),
            Handler::Open(super::member_widgets::ROOT.into()),
        )
        .mark(blocks::glyph_mark("Grid", "graphite"))
        .chevron()
        .into_block();
        let apps_row = blocks::row(
            &mut b.sel,
            "row/apps",
            &settings_words::settings_apps(EN),
            Handler::Open(super::setup::CONNECTED_APPS.to_owned()),
        )
        .mark(blocks::glyph_mark("Smartphone", "graphite"))
        .chevron()
        .into_block();
        let export_row = blocks::row(
            &mut b.sel,
            "row/export",
            &settings_words::settings_export(EN),
            Handler::Tag(OPEN_EXPORT.to_owned()),
        )
        .mark(blocks::glyph_mark("Upload", "graphite"))
        .chevron()
        .into_block();
        let recovery_key_row = blocks::row(
            &mut b.sel,
            "row/recovery-key",
            &settings_words::settings_show_recovery_key(EN),
            Handler::Tag(OPEN_RECOVERY.to_owned()),
        )
        .mark(blocks::glyph_mark("Key", "state.amber"))
        .chevron()
        .into_block();
        let version = blocks::still_row(
            &mut b.sel,
            "row/version",
            &settings_words::settings_version(EN),
        )
        .trailing(env!("CARGO_PKG_VERSION"), wire::RoomTone::Unspecified)
        .into_block();

        let alerts_off = super::notify_words::alert_off(b);
        let mut sections = vec![
            blocks::section(
                &mut b.sel,
                "section/appearance",
                &settings_words::settings_appearance(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(appearance_block)
            .block(blocks::footnote(&settings_words::settings_appearance_note(
                EN,
            )))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/units",
                &settings_words::settings_units(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(units_block)
            .block(blocks::footnote(&settings_words::settings_units_note(EN)))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/apps",
                &settings_words::settings_apps_section(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(apps_row)
            .block(widgets_row)
            .block(setup_row)
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/locker",
                &settings_words::settings_locker(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(fill_row)
            .block(locker_lock_block)
            .block(blocks::footnote(&if locker_lock == "minute" {
                settings_words::settings_locker_lock_note_minute(EN)
            } else {
                settings_words::settings_locker_lock_note(EN)
            }))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/notifications",
                &settings_words::settings_notifications(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .blocks(alerts_off)
            .block(details_row)
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/backup",
                &settings_words::settings_backup(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(backup_row)
            .block(restore_row)
            .block(export_row)
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/recovery-key",
                &settings_words::settings_recovery_key(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(recovery_key_row)
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/about",
                &settings_words::settings_about(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(version)
            .into_block(),
        ];
        if self.secrets.needs_a_saved_copy() {
            sections.insert(
                sections.len() - 1,
                blocks::footnote(&settings_words::settings_recovery_unsaved(EN)),
            );
        }
        if let Some(launcher) = launcher_section {
            sections.insert(1, launcher);
        }
        room(wire::RoomKind::PushedPage, SETTINGS)
            .title(&settings_words::settings_title(EN))
            .back(&mut b.sel, &home_words::band_home(EN))
            .ready(sections)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        if tag == OPEN_BACKUP {
            return open_backup_page(crate::backup::routes::from_settings());
        }
        if tag == OPEN_RESTORE {
            return Outcome::effect(
                "restore:opened",
                wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen {
                    route: Some(crate::custody::routes::restore()),
                }),
            );
        }
        if tag == OPEN_RECOVERY {
            return Outcome::effect(
                "recovery:opened",
                wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen {
                    route: Some(crate::custody::routes::show()),
                }),
            );
        }
        if tag == OPEN_EXPORT {
            return Outcome::effect(
                "export:opened",
                wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen {
                    route: Some(crate::shell::routes::export()),
                }),
            );
        }
        let Input::Option(choice) = input else {
            return Outcome::default();
        };
        let (key, refused) = match tag {
            "appearance" => (
                APPEARANCE_KEY,
                settings_words::settings_appearance_refused(EN),
            ),
            LAUNCHER_TAG => {
                let kept = keep(
                    e,
                    LAUNCHER_KEY,
                    choice,
                    &settings_words::settings_launcher_refused(EN),
                );
                if kept.status.is_some() {
                    return kept;
                }
                return Outcome::effect(
                    "launcher:set",
                    wire::shell_effect::Kind::SetAppIcon(wire::ShellSetAppIcon {
                        name: choice.to_owned(),
                    }),
                );
            }
            "units" => (UNITS_KEY, settings_words::settings_units_refused(EN)),
            "locker-lock" => (
                LOCKER_LOCK_KEY,
                settings_words::settings_locker_lock_refused(EN),
            ),
            _ => return Outcome::default(),
        };
        keep(e, key, choice, &refused)
    }
}

fn keep(e: &mut Event<'_>, key: &str, value: &str, refused: &str) -> Outcome {
    match e
        .door
        .device_put(key, &json!({ "v": 1, "value": value }).to_string())
    {
        Ok(()) => Outcome::default(),
        Err(_) => Outcome::refuse(refused),
    }
}

/// SHOW DETAILS (the NotifyShowDetails board): the one switch, what it changes, and what a
/// notification looks like each way. Off, the samples say what a notification really says.
struct ShowDetails;

impl ShowDetails {
    fn samples(
        b: &mut Build<'_>,
        id: &str,
        heading: &str,
        samples: [(String, String); 2],
    ) -> wire::RoomBlock {
        let rows: Vec<_> = samples
            .into_iter()
            .enumerate()
            .map(|(n, (title, body))| {
                blocks::notice(
                    &mut b.sel,
                    &format!("{id}/{n}"),
                    &settings_words::settings_details_source(EN),
                    &title,
                    &body,
                )
            })
            .collect();
        blocks::section(&mut b.sel, id, heading)
            .style(wire::RoomSectionStyle::Eyebrow)
            .blocks(rows)
            .into_block()
    }
}

impl RoomScreen for ShowDetails {
    fn key(&self) -> String {
        SETTINGS_DETAILS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let shown = stored(b, DETAILS_KEY, "on") != "off";
        let switch = form::toggle(
            &mut b.sel,
            "details",
            &settings_words::settings_details(EN),
            shown,
        )
        .build();
        let door = b.door;
        let sample = |words: &str, at: &str| fill(words, &[("time", &door.time_at(at))]);
        let on = Self::samples(
            b,
            "section/on",
            &settings_words::settings_details_on(EN),
            [
                (
                    settings_words::settings_details_sample_task(EN),
                    sample(
                        &settings_words::settings_details_sample_task_when(EN),
                        "09:00",
                    ),
                ),
                (
                    settings_words::settings_details_sample_event(EN),
                    sample(
                        &settings_words::settings_details_sample_event_when(EN),
                        "14:00",
                    ),
                ),
            ],
        );
        let off = Self::samples(
            b,
            "section/off",
            &settings_words::settings_details_off(EN),
            [
                (
                    words::notify_private_task(EN),
                    words::notify_private_body(EN),
                ),
                (
                    words::notify_private_event(EN),
                    words::notify_private_body(EN),
                ),
            ],
        );
        let mut content = Vec::from_iter(super::notify_words::alert_off(b));
        content.extend([
            form::form(
                vec![switch],
                Vec::new(),
                form::Save::Autosave(form::autosave(wire::RoomAutosavePhase::Clean, "")),
            ),
            blocks::footnote(&settings_words::settings_details_note(EN)),
            on,
            off,
        ]);
        room(wire::RoomKind::Sheet, SETTINGS_DETAILS)
            .title(&settings_words::settings_notifications(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::notify_words::alert_settings(tag) {
            return outcome;
        }
        let ("details", Input::Flag(on)) = (tag, input) else {
            return Outcome::default();
        };
        keep(
            e,
            DETAILS_KEY,
            if *on { "on" } else { "off" },
            &settings_words::settings_details_refused(EN),
        )
    }
}

/// Backup is the native `backup.home` screen, main's Backup page: the band's Backup tab and Home's
/// status line select it, and Settings' Backup row opens it inside Settings.
pub const OPEN_BACKUP: &str = "backup:open";
const OPEN_EXPORT: &str = "settings:export";
const OPEN_RESTORE: &str = "settings:restore";
const OPEN_RECOVERY: &str = "settings:recovery-key";

#[must_use]
pub fn open_backup() -> Outcome {
    open_backup_page(crate::backup::routes::home())
}

fn open_backup_page(route: wire::Route) -> Outcome {
    Outcome::effect(
        "backup:opened",
        wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen { route: Some(route) }),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::super::around::tests::{made, vault};
    use super::super::door::{Done, Door, Refused};
    use super::super::rooms::Rooms;
    use super::super::selector::Act;
    use super::*;

    const MINUTE_MS: i64 = 60_000;

    struct Phone {
        path: std::path::PathBuf,
        now: Cell<i64>,
        backup: wire::BackupStatusResponse,
        found: String,
        asked: RefCell<Vec<&'static str>>,
    }

    impl Phone {
        fn new(handle: &centraid_core::Handle) -> Self {
            let (path, now) = handle
                .with_vault(|vault| Ok((vault.path().to_owned(), vault.clock().now_ms())))
                .expect("a vault");
            Self {
                path,
                now: Cell::new(now + 2 * MINUTE_MS),
                backup: wire::BackupStatusResponse {
                    acked_at_ms: Some(now),
                    destinations: vec![wire::Destination {
                        gateway_id: "study".to_owned(),
                        label: "Study computer".to_owned(),
                        last_seen_ms: now,
                        last_ack_ms: now,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                found: String::new(),
                asked: RefCell::default(),
            }
        }
    }

    impl Door for Phone {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!("looking does not act")
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!("looking does not undo")
        }

        fn now_ms(&self) -> i64 {
            self.now.get()
        }

        fn device_get(&self, _: &str) -> Option<String> {
            self.asked.borrow_mut().push("device");
            None
        }

        fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
            self.asked.borrow_mut().push("vault");
            centraid_domain::read::Reader::open(&self.path).map_err(Refused::unread)
        }

        fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
            self.asked.borrow_mut().push("core");
            let Some(wire::request::Kind::BackupStatus(_)) = &request.kind else {
                return Err(Refused("not asked here".to_owned()));
            };
            Ok(wire::Response {
                kind: Some(wire::response::Kind::BackupStatus(self.backup.clone())),
            })
        }

        fn search_latest(
            &self,
            _: &centraid_search::runner::Job,
        ) -> Option<centraid_search::runner::Status> {
            self.asked.borrow_mut().push("search");
            Some(centraid_search::runner::Status::Ready(Ok(
                centraid_search::runner::Batch {
                    page: centraid_search::Page {
                        rows: vec![centraid_search::Target {
                            entity: "thread".to_owned(),
                            id: self.found.clone(),
                            ..Default::default()
                        }],
                        next: None,
                    },
                    corrected: String::new(),
                    indexing: false,
                    scope: String::new(),
                },
            )))
        }
    }

    #[test]
    fn photos_refresh_the_import_count_until_the_ledger_catches_up() {
        fn subtitle(room: &wire::Room) -> &str {
            &room.header.as_ref().expect("library header").subtitle
        }

        let dir = tempfile::tempdir().expect("a directory");
        let handle = vault(dir.path(), "photos-import");
        let mut phone = Phone::new(&handle);
        phone.backup = wire::BackupStatusResponse {
            photos_total: 4,
            discovery_pending: 2,
            ..Default::default()
        };
        let mut rooms = Rooms::new(super::super::photos::registry());
        let opened = rooms.open(&phone, "photos", "main", true).expect("library");
        assert_eq!(subtitle(&opened.room), "2 of 4 photos");

        phone.backup.photos_total = 3;
        phone.backup.discovery_pending = 1;
        let refreshed = rooms.changed(&phone, ["backup"]);
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].instance, opened.instance);
        assert_eq!(subtitle(&refreshed[0].room), "2 of 3 photos");

        phone.backup.discovery_pending = 0;
        let settled = rooms.changed(&phone, ["backup"]);
        assert_eq!(settled.len(), 1);
        assert!(subtitle(&settled[0].room).is_empty());
        assert!(rooms.changed(&phone, ["backup"]).is_empty());
    }

    fn minute() -> wire::RoomEvent {
        wire::RoomEvent {
            kind: Some(wire::room_event::Kind::Minute(wire::RoomMinute {})),
        }
    }

    /// Opens `key`, lets the minutes pass that turn `says` into each of `then`, and checks that
    /// only those are drawn and that nothing is read again for any of them.
    fn ages(
        rooms: &mut Rooms,
        phone: &Phone,
        opened: &wire::RoomShown,
        says: &str,
        then: &[(i64, &str)],
    ) {
        let text = |shown: &wire::RoomShown| format!("{:?}", shown.room);
        assert!(text(opened).contains(says), "{}", text(opened));
        assert!(opened.room.as_ref().is_some_and(|room| room.tells_time));
        phone.asked.borrow_mut().clear();
        let mut tick = |after: i64| {
            phone.now.set(phone.now.get() + after);
            rooms
                .event(phone, opened.instance, &minute())
                .expect("the minute is taken")
                .map(|shown| text(&shown.wire()))
        };
        assert_eq!(tick(1), None, "no word changed");
        for (after, said) in then {
            let shown = tick(*after).expect("the words changed");
            assert!(shown.contains(said) && !shown.contains(says), "{shown}");
            assert_eq!(tick(1), None, "said once");
        }
        assert_eq!(*phone.asked.borrow(), Vec::<&str>::new());
    }

    #[test]
    fn a_page_says_how_long_ago_the_backup_was_each_minute_without_reading_again() {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = vault(dir.path(), "aging");
        made(
            &handle,
            "note.create",
            serde_json::json!({ "title": "Plans", "body": "" }),
        );
        for (key, registry) in [
            (HOME, super::super::home::registry()),
            (SETTINGS, registry()),
            (
                super::super::setup::COURTYARD,
                super::super::setup::registry(),
            ),
        ] {
            let phone = Phone::new(&handle);
            let mut rooms = Rooms::new(registry);
            let opened = rooms.open(&phone, key, "main", true).expect(key).wire();
            ages(
                &mut rooms,
                &phone,
                &opened,
                "Backed up 2 minutes ago",
                &[
                    (MINUTE_MS, "Backed up 3 minutes ago"),
                    (57 * MINUTE_MS, "Backed up 1 hour ago"),
                ],
            );
        }
    }

    #[test]
    fn a_chat_found_by_search_says_how_long_ago_it_was_each_minute() {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = vault(dir.path(), "aging-chat");
        let saved = handle
            .command(
                "thread.save_turn",
                &serde_json::json!({ "turn": {
                    "question": { "text": "plan the trip" },
                    "answer": { "outcome": "answered", "text": "ok" }
                } }),
                "turn",
            )
            .expect("a chat");
        let phone = Phone {
            found: saved.output["thread_id"]
                .as_str()
                .expect("its id")
                .to_owned(),
            ..Phone::new(&handle)
        };
        let mut rooms = Rooms::new(super::super::chat::registry());
        let shown = rooms
            .open(&phone, super::super::chat::THREADS, "main", true)
            .expect("the chats")
            .wire();
        assert!(!shown.room.as_ref().is_some_and(|room| room.tells_time));
        let mut send = |shown: &wire::RoomShown, kind| {
            rooms
                .event(
                    &phone,
                    shown.instance,
                    &wire::RoomEvent { kind: Some(kind) },
                )
                .expect("taken")
                .expect("shown")
                .wire()
        };
        let field = |shown: &wire::RoomShown| {
            let room = shown.room.as_ref().expect("a room");
            room.search.as_ref().expect("a search").selector_id.clone()
        };
        let opened = send(
            &shown,
            wire::room_event::Kind::Tap(wire::RoomTap {
                selector_id: field(&shown),
                ..Default::default()
            }),
        );
        let found = send(
            &opened,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: field(&opened),
                seq: 1,
                value: Some(wire::room_change::Value::Text("trip".to_owned())),
            }),
        );
        ages(
            &mut rooms,
            &phone,
            &found,
            "2 min ago",
            &[(MINUTE_MS, "3 min ago"), (57 * MINUTE_MS, "1 hr ago")],
        );
    }

    fn options(texts: &[&str]) -> Vec<(&'static str, String)> {
        texts.iter().map(|text| ("v", (*text).to_owned())).collect()
    }

    #[test]
    fn a_choice_is_a_menu_when_it_has_over_three_options_or_a_long_label() {
        assert!(!choice_needs_menu(&options(&["System", "Light", "Dark"])));
        assert!(choice_needs_menu(&options(&["A", "B", "C", "D"])));
        assert!(choice_needs_menu(&options(&[
            "Immediately",
            "After 1 minute"
        ])));
    }
}
