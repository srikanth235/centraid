//! Home, Settings, and Backup system rooms. Backup status comes from the core, while Settings
//! preferences are stored on the device under the registered `settings.*` keys.

use centraid_api_proto::core_v1 as wire;
use serde_json::{Value, json};

use super::blocks::{self, Confirm};
use super::form;

use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use crate::backup::rule::TransferRule;
use crate::backup::{line, reading};
use crate::strings::{
    Locale, home as home_words, room as words, settings as settings_words, shared,
};

pub const HOME: &str = "home";
pub const SETTINGS: &str = "settings";
pub const SETTINGS_RECOVERY: &str = "settings/recovery-key";
pub const SETTINGS_DETAILS: &str = "settings/details";
pub const SETTINGS_DOWNLOADS: &str = "settings/downloads";

const EN: Locale = Locale::En;

const BACKUP_TABLES: [&str; 2] = ["backup", "blob"];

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
    Registry::new()
        .exact(SETTINGS, || Box::new(Settings))
        .exact(SETTINGS_RECOVERY, || Box::new(RecoveryKeyConfirm))
        .exact(SETTINGS_DETAILS, || Box::new(ShowDetails))
        .exact(SETTINGS_DOWNLOADS, || Box::new(Downloads))
        .merge(super::follow::registry())
        .merge(super::people::registry())
        .merge(super::money::registry())
        .merge(super::calendar::registry())
        .merge(super::reminders::registry())
        .merge(super::notes::registry())
        .merge(super::docs::registry())
        .merge(super::photos::registry())
        .merge(super::health::registry())
        .merge(super::locker::registry())
        .merge(super::organize::registry())
        .merge(super::person_links::registry())
        .merge(super::chat::registry())
        .merge(super::home::registry())
        .merge(super::setup::registry())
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

fn status_of(door: &dyn super::door::Door) -> Result<wire::BackupStatusResponse, String> {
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

pub(super) fn the_line(
    door: &dyn super::door::Door,
) -> Result<(wire::BackupLine, reading::Reading, i64), String> {
    let status = status_of(door)?;
    let reading = reading::Reading::from_wire(&status);
    let now = door.now_ms();
    Ok((
        line::line(EN, Some(&reading), reading.frozen, false, now),
        reading,
        now,
    ))
}

pub(super) fn tone_of(tone: i32) -> wire::RoomTone {
    match wire::backup_line::Tone::try_from(tone) {
        Ok(wire::backup_line::Tone::Urgent) => wire::RoomTone::Warning,
        Ok(wire::backup_line::Tone::Attention) => wire::RoomTone::Seam,
        _ => wire::RoomTone::Neutral,
    }
}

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

struct Settings;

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
            let labels = [
                settings_words::settings_appearance_light(EN),
                settings_words::settings_appearance_dark(EN),
                settings_words::settings_launcher_mono(EN),
            ];
            let options = LAUNCHERS
                .iter()
                .zip(labels)
                .map(|(value, text)| blocks::option(value, &text, *value == chosen))
                .collect();
            Some(
                blocks::section(
                    &mut b.sel,
                    "section/launcher",
                    &settings_words::settings_launcher(EN),
                )
                .style(wire::RoomSectionStyle::Eyebrow)
                .block(blocks::choice_block(blocks::choice(
                    &mut b.sel,
                    "choice/launcher",
                    "",
                    wire::RoomChoiceStyle::Segmented,
                    false,
                    options,
                    LAUNCHER_TAG,
                )))
                .block(blocks::quiet(&settings_words::settings_launcher_note(EN)))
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
        let backup_meta = the_line(b.door)
            .map(|(line, ..)| line.sentence)
            .unwrap_or_default();
        let backup_row = blocks::row(
            &mut b.sel,
            "row/backup",
            &settings_words::settings_backup(EN),
            Handler::Tag(OPEN_BACKUP.to_owned()),
        )
        .meta(&backup_meta)
        .mark(blocks::glyph_mark("Backup", "graphite"))
        .chevron()
        .into_block();
        let download_row = blocks::row(
            &mut b.sel,
            "row/download",
            &settings_words::settings_download_settings(EN),
            Handler::Open(SETTINGS_DOWNLOADS.to_owned()),
        )
        .meta(&rule_of(b.door).short(EN))
        .mark(blocks::glyph_mark("Download", "graphite"))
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
            Handler::Open(SETTINGS_RECOVERY.to_owned()),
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

        let mut sections = vec![
            blocks::section(
                &mut b.sel,
                "section/appearance",
                &settings_words::settings_appearance(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(appearance_block)
            .block(blocks::quiet(&settings_words::settings_appearance_note(EN)))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/units",
                &settings_words::settings_units(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(units_block)
            .block(blocks::quiet(&settings_words::settings_units_note(EN)))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/locker",
                &settings_words::settings_locker(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(locker_lock_block)
            .block(blocks::quiet(&settings_words::settings_locker_lock_note(
                EN,
            )))
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/notifications",
                &settings_words::settings_notifications(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(details_row)
            .into_block(),
            blocks::section(
                &mut b.sel,
                "section/backup",
                &settings_words::settings_backup(EN),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .block(backup_row)
            .block(download_row)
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
        if !key_prompt_answered(b.door) {
            sections.insert(
                sections.len() - 1,
                blocks::quiet(&settings_words::settings_recovery_only_here(EN)),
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
        if tag == OPEN_BACKUP {
            return open_backup();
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
                    "calendar",
                    "",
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
        let on = Self::samples(
            b,
            "section/on",
            &settings_words::settings_details_on(EN),
            [
                (
                    settings_words::settings_details_sample_task(EN),
                    settings_words::settings_details_sample_task_when(EN),
                ),
                (
                    settings_words::settings_details_sample_event(EN),
                    settings_words::settings_details_sample_event_when(EN),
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
        room(wire::RoomKind::Sheet, SETTINGS_DETAILS)
            .title(&settings_words::settings_notifications(EN))
            .ready(vec![
                form::form(
                    vec![switch],
                    Vec::new(),
                    form::Save::Autosave(form::autosave(wire::RoomAutosavePhase::Clean, "")),
                ),
                blocks::quiet(&settings_words::settings_details_note(EN)),
                on,
                off,
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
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

fn rule_of(door: &dyn super::door::Door) -> TransferRule {
    TransferRule::of(door.device_get(crate::backup::rule::RULE_KEY).as_deref())
}

fn key_prompt_answered(door: &dyn super::door::Door) -> bool {
    door.device_get(crate::backup::rule::KEY_PROMPT_KEY)
        .is_some_and(|text| !text.is_empty())
}

/// The transfer rule as a sheet: one radio list, set per phone.
struct Downloads;

impl RoomScreen for Downloads {
    fn key(&self) -> String {
        SETTINGS_DOWNLOADS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let current = rule_of(b.door);
        let options = TransferRule::ALL
            .into_iter()
            .map(|rule| blocks::option(rule.stored(), &rule.sentence(EN), rule == current))
            .collect();
        let choice = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "downloads/rule",
            "",
            wire::RoomChoiceStyle::List,
            false,
            options,
            "rule",
        ));
        let mut done = blocks::action(
            &mut b.sel,
            "downloads/done",
            &shared::kit_done(EN),
            "",
            Handler::Tag("done".to_owned()),
        );
        done.primary = true;
        room(wire::RoomKind::Sheet, SETTINGS_DOWNLOADS)
            .title(&settings_words::settings_downloads(EN))
            .foot(done)
            .ready(vec![
                blocks::quiet(&settings_words::settings_downloads_note(EN)),
                choice,
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("done", _) => Outcome {
                nav: Nav::Pop,
                ..Outcome::default()
            },
            ("rule", Input::Option(choice)) => {
                match e.door.device_put(crate::backup::rule::RULE_KEY, choice) {
                    Ok(()) => Outcome::default(),
                    Err(_) => Outcome::refuse(&settings_words::settings_downloads_refused(EN)),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// Backup is the native `backup.home` screen, main's Backup page: the band's Backup tab, Home's
/// status line and Settings' Backup row all open it.
pub const OPEN_BACKUP: &str = "backup:open";
const OPEN_EXPORT: &str = "settings:export";

#[must_use]
pub fn open_backup() -> Outcome {
    Outcome::effect(
        "backup:opened",
        wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen {
            route: Some(crate::backup::routes::home()),
        }),
    )
}

struct RecoveryKeyConfirm;

impl RoomScreen for RecoveryKeyConfirm {
    fn key(&self) -> String {
        SETTINGS_RECOVERY.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Owner,
                title: &settings_words::settings_recovery_key(EN),
                body: &shared::owner_reason_reveal(EN),
                warning: "",
                confirm_label: &settings_words::settings_show_recovery_key(EN),
                confirm: Handler::Tag("recovery:owner".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, SETTINGS_RECOVERY)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "recovery:owner" {
            let mut outcome = Outcome::effect(
                "recovery:opened",
                wire::shell_effect::Kind::OpenScreen(wire::ShellOpenScreen {
                    route: Some(crate::custody::routes::show()),
                }),
            );
            outcome.nav = Nav::Pop;
            return outcome;
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::choice_needs_menu;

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
