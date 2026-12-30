//! Filling in other apps (#1301): the pages over another app, one for each thing its login box can ask.
//! Each opens on what the phone said and reads Locker only once the owner was checked for it. The desk
//! (`centraid_core::locker_fill`) holds the ask, the key and the password; a page holds none of them.

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_fill::backup::Backup;
use centraid_core::locker_fill::{
    ALLOWED_KEY, About, Allowed, Boxes, Desk, Filled, Keep, Kept, Login, Made, Place, ROOM,
    Refusal, View,
};
use centraid_vault::commands::locker::addresses::passkey_site;
use wire::FollowGrant;
use wire::shell_effect_result::Outcome as Answer;
use wire::shell_fill_answer::Answer as Fill;

use super::blocks::{self, Confirm};
use super::door::Door;
use super::form;
use super::frame::{Frame, room};
use super::locker::{check_words, item_mark, owner_check, refused_line, screen_lock_settings};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use crate::strings::{Locale, fill, home as home_words, locker as words, shared};

const EN: Locale = Locale::En;
pub(super) const UNLOCK: &str = "fill:unlock";
/// Pages of the iPhone's extension with no ask behind them: the app has to write its copy, or the member
/// turned this kind of filling off.
pub(super) const NOT_READY: &str = "not-ready";
pub(super) const OFF: &str = "off";
const SCREEN_LOCK: &str = "fill:screen-lock";
/// More would be a list nobody reads: past it the search finds the rest.
const MOST_ROWS: usize = 100;

/// How to turn filling on, and what may be filled.
pub(super) const TURN_ON: &str = "settings/locker-fill";
const TURNED_ON: &str = "fill:turned-on";
const AUTOFILL: &str = "autofill";

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(TURN_ON, || Box::new(TurnOn::default()))
        .with(Box::new(|key: &str| {
            key.strip_prefix(ROOM)
                .map(|id| Box::new(FillRoom::of(id)) as Box<dyn RoomScreen>)
        }))
}

/// Ask the phone whether it fills from here, when the page that says so opens or comes back.
pub(super) fn check(key: &str) -> Option<Outcome> {
    (key == TURN_ON).then(|| {
        Outcome::effect(
            TURNED_ON,
            wire::shell_effect::Kind::PermissionStatus(wire::ShellPermissionStatus {
                kind: AUTOFILL.to_owned(),
            }),
        )
    })
}

#[derive(Default)]
struct TurnOn {
    grant: FollowGrant,
}

impl TurnOn {
    fn steps(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
        let ios = b.door.platform() == "ios";
        let (where_, turn, under) = if ios {
            (
                words::fill_on_open_ios(EN),
                words::fill_on_turn_ios(EN),
                words::fill_on_under_ios(EN),
            )
        } else {
            (
                words::fill_on_open_android(EN),
                words::fill_on_turn_android(EN),
                words::fill_on_under_android(EN),
            )
        };
        let steps = vec![
            blocks::row(
                &mut b.sel,
                "step/open",
                &words::fill_on_open(EN),
                Handler::Tag("open".to_owned()),
            )
            .meta(&where_)
            .chevron()
            .into_block(),
            blocks::still_row(&mut b.sel, "step/turn", &turn)
                .meta(&under)
                .into_block(),
            blocks::still_row(&mut b.sel, "step/back", &words::fill_on_back(EN))
                .meta(&words::fill_on_says(EN))
                .into_block(),
        ];
        let open = primary(b, "open", &home_words::refused_open_settings(EN), "open");
        vec![
            blocks::section(&mut b.sel, "section/steps", "")
                .blocks(steps)
                .into_block(),
            blocks::action_stack(vec![open]),
        ]
    }
}

impl RoomScreen for TurnOn {
    fn key(&self) -> String {
        TURN_ON.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, TURN_ON).title(&words::fill_on_title(EN));
        if self.grant == FollowGrant::Unavailable {
            return page
                .ready(vec![blocks::prose(&words::fill_on_cannot(EN))])
                .build();
        }
        let mut content = vec![blocks::prose(&words::fill_on_what(EN))];
        if matches!(self.grant, FollowGrant::Granted | FollowGrant::Limited) {
            content.push(
                blocks::section(&mut b.sel, "section/state", "")
                    .block(
                        blocks::row(
                            &mut b.sel,
                            "state",
                            &words::fill_on_state(EN),
                            Handler::Tag("open".to_owned()),
                        )
                        .meta(&words::fill_on_on(EN))
                        .chevron()
                        .into_block(),
                    )
                    .into_block(),
            );
        } else {
            content.extend(Self::steps(b));
        }
        let (allowed, codes) = b
            .door
            .locker_fill()
            .map_or((Allowed::default(), true), |desk| {
                (desk.allowed(), desk.fills_codes())
            });
        let mut switches = vec![
            form::toggle(
                &mut b.sel,
                "logins",
                &words::fill_on_logins(EN),
                allowed.logins,
            )
            .build(),
        ];
        if codes {
            switches.push(
                form::toggle(
                    &mut b.sel,
                    "codes",
                    &words::fill_on_codes(EN),
                    allowed.codes,
                )
                .build(),
            );
        }
        if self.grant != FollowGrant::Limited {
            switches.push(
                form::toggle(
                    &mut b.sel,
                    "passkeys",
                    &words::fill_on_passkeys(EN),
                    allowed.passkeys,
                )
                .build(),
            );
        }
        let switches = form::form(
            switches,
            Vec::new(),
            form::Save::Autosave(form::autosave(wire::RoomAutosavePhase::Clean, "")),
        );
        content.extend([
            blocks::section(&mut b.sel, "section/allowed", &words::fill_on_may(EN))
                .block(switches)
                .into_block(),
            blocks::footnote(&words::fill_on_note(EN)),
        ]);
        if !codes {
            content.push(blocks::footnote(&words::fill_on_no_codes(EN)));
        }
        if b.door.platform() == "android" {
            content.push(blocks::footnote(&words::fill_on_chrome(EN)));
        }
        if b.door.platform() == "ios" && allowed.passkeys {
            content.push(blocks::footnote(&words::fill_on_more_ios(EN)));
        }
        page.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            (TURNED_ON, Input::Effect(result)) => {
                self.grant = match &result.outcome {
                    Some(Answer::Grant(answer)) => answer.grant(),
                    _ => FollowGrant::Unspecified,
                };
                Outcome::default()
            }
            ("open", Input::Tap) => Outcome::effect(
                "fill:settings",
                wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
                    system: AUTOFILL.to_owned(),
                    choose: false,
                }),
            ),
            ("logins" | "codes" | "passkeys", Input::Flag(on)) => {
                let kept = e.door.locker_fill().map(|desk| {
                    let mut allowed = desk.allowed();
                    match tag {
                        "logins" => allowed.logins = *on,
                        "codes" => allowed.codes = *on,
                        _ => allowed.passkeys = *on,
                    }
                    e.door.device_put(ALLOWED_KEY, &allowed.kept())
                });
                match kept {
                    Some(Ok(())) => Outcome::default(),
                    _ => Outcome::refuse(&words::fill_on_refused(EN)),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// What the keyboard may say before anything in Locker is read.
pub(super) fn offered(
    desk: Option<&Desk>,
    offered: &wire::LockerFillOffered,
) -> wire::LockerFillResponse {
    let place = Place::of(offered.place.as_ref()).shown();
    let suggestion = desk
        .filter(|desk| {
            let allowed = desk.allowed();
            allowed.of_boxes(Boxes::of(&offered.boxes)).any()
                || offered.passkey && allowed.passkeys && passkey_site(&place).is_some()
        })
        .map(|_| wire::LockerFillSuggestion {
            title: words::title(EN),
            subtitle: place.clone(),
            all_label: words::fill_all(EN),
        });
    wire::LockerFillResponse {
        suggestion,
        ..Default::default()
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Asked,
    /// A login kept for another address was chosen.
    Elsewhere(Login),
    /// These have another password for the login to keep.
    Choose(Vec<Login>),
    /// The answer went out.
    Done,
}

struct FillRoom {
    id: String,
    stage: Stage,
    /// Whether the phone was asked for the owner once: it is asked again only by a tap.
    checked: bool,
    failure: String,
    shown: bool,
    passkey: Option<String>,
}

impl FillRoom {
    fn of(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            stage: Stage::Asked,
            checked: false,
            failure: String::new(),
            shown: false,
            passkey: None,
        }
    }

    fn sheet(&self, b: &mut Build<'_>, title: &str) -> Frame {
        room(wire::RoomKind::Sheet, &self.key())
            .title(title)
            .back_to(
                &mut b.sel,
                &shared::kit_cancel(EN),
                Handler::Tag("fill:close".to_owned()),
            )
            .secure()
    }

    fn said(&self, b: &mut Build<'_>, sentence: &str) -> wire::Room {
        self.sheet(b, &words::title(EN))
            .ready(vec![blocks::empty(
                blocks::glyph("Lock", "app.locker"),
                sentence,
                None,
            )])
            .build()
    }

    fn wall(&self, b: &mut Build<'_>, desk: &Desk, place: &str) -> wire::Room {
        let refused = desk
            .refusals()
            .ok()
            .and_then(|refused| refused_line(b.door, refused));
        let failure = [refused.as_deref(), Some(self.failure.as_str())]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let biometry = b.door.biometry();
        let wall = if biometry == "unsecured" && b.door.platform() == "android" {
            let setup = blocks::action(
                &mut b.sel,
                "wall/settings",
                &words::wall_settings(EN),
                "",
                Handler::Tag(SCREEN_LOCK.to_owned()),
            );
            blocks::wall(
                &home_words::locker_first_title(EN),
                &words::wall_setup(EN),
                &words::wall_return(EN),
                setup,
                &failure,
            )
        } else {
            let (body, label, icon) = check_words(&biometry);
            let unlock = blocks::action(
                &mut b.sel,
                "wall/unlock",
                &label,
                icon,
                Handler::Tag("fill:check".to_owned()),
            );
            let note = if place.is_empty() {
                String::new()
            } else {
                fill(&words::fill_for(EN), &[("place", place)])
            };
            let mut wall = blocks::wall(&words::wall_title(EN), &body, &note, unlock, &failure);
            if let Some(wire::room_block::Kind::Wall(wall)) = &mut wall.kind {
                wall.ask_now = !self.checked;
            }
            wall
        };
        self.sheet(b, &words::title(EN)).ready(vec![wall]).build()
    }

    fn pick(&self, b: &mut Build<'_>, desk: &Desk, place: &str) -> wire::Room {
        let logins = match desk.logins(&self.id) {
            Ok(logins) => logins,
            Err(refusal) => return self.said(b, &sentence(&refusal, &words::fill_failed(EN))),
        };
        let term = b.ui.search_term().trim().to_lowercase();
        let found = |login: &&Login| {
            term.is_empty()
                || [&login.title, &login.account, &login.address]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&term))
        };
        let mut content = Vec::new();
        let mut left = MOST_ROWS;
        let mut more = false;
        for (id, heading, list) in [
            (
                "section/here",
                fill(&words::fill_for(EN), &[("place", place)]),
                &logins.here,
            ),
            (
                "section/others",
                if logins.here.is_empty() {
                    String::new()
                } else {
                    words::fill_others(EN)
                },
                &logins.others,
            ),
        ] {
            let mut listed = list.iter().filter(found);
            let rows: Vec<_> = listed
                .by_ref()
                .take(left)
                .map(|login| login_row(b, login, "fill:login:").into_block())
                .collect();
            left -= rows.len();
            more |= listed.next().is_some();
            if !rows.is_empty() {
                content.push(
                    blocks::section(&mut b.sel, id, &heading)
                        .blocks(rows)
                        .into_block(),
                );
            }
        }
        if content.is_empty() {
            content.push(if term.is_empty() {
                blocks::empty(
                    blocks::glyph("Lock", "app.locker"),
                    &words::fill_empty(EN),
                    None,
                )
            } else {
                blocks::no_match("app.locker", b.ui.search_term().trim())
            });
        } else {
            if more {
                content.push(blocks::footnote(&words::fill_more(EN)));
            }
            content.push(blocks::footnote(&words::fill_pick_note(EN)));
        }
        self.sheet(b, &words::fill_pick(EN))
            .search(&mut b.sel, b.ui, &words::fill_search(EN))
            .ready(content)
            .build()
    }

    fn elsewhere(&self, b: &mut Build<'_>, login: &Login, at: &Place) -> wire::Room {
        let place = at.shown();
        let body = match (login.address.is_empty(), place.is_empty()) {
            (false, false) if login.address == place && at.is_app() => {
                words::fill_elsewhere_same_app(EN)
            }
            (false, false) if login.address == place => words::fill_elsewhere_same_site(EN),
            (false, false) => words::fill_elsewhere_both(EN),
            (true, false) => words::fill_elsewhere_no_address(EN),
            (false, true) => words::fill_elsewhere_unread(EN),
            (true, true) => words::fill_elsewhere_neither(EN),
        };
        let title = words::fill_elsewhere_title(EN);
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &fill(
                    &body,
                    &[
                        ("title", &login.title),
                        ("kept", &login.address),
                        ("place", &place),
                    ],
                ),
                warning: "",
                confirm_label: &words::fill_anyway(EN),
                confirm: Handler::Tag("fill:anyway".to_owned()),
                cancel_label: &words::fill_back(EN),
                cancel: Handler::Tag("fill:back".to_owned()),
            },
        );
        self.sheet(b, &title).ready(vec![confirm]).build()
    }

    fn save(&self, b: &mut Build<'_>, desk: &Desk, place: &Place, username: &str) -> wire::Room {
        let name = place.name();
        let shown = place.shown();
        let card = blocks::section(&mut b.sel, "section/login", "").block(
            blocks::still_row(&mut b.sel, "save/login", &name)
                .mark(item_mark(&name))
                .meta(if shown == name { "" } else { &shown })
                .into_block(),
        );
        let mut facts = Vec::new();
        if !username.is_empty() {
            facts.push(blocks::fact(
                &words::save_username(EN),
                username,
                wire::RoomFactKind::Text,
            ));
        }
        let mut password = blocks::sealed_fact(
            &mut b.sel,
            &words::save_password(EN),
            "save/password",
            Handler::Tag("save:show".to_owned()),
        );
        if self.shown
            && let Ok(plain) = desk.password_to_keep(&self.id)
        {
            password.value.push_str(&plain);
            password.sealed = false;
        }
        facts.push(password);
        let save = primary(b, "save/save", &shared::kit_save(EN), "save:save");
        let not_now = quiet(b, "save/not-now", &words::fill_not_now(EN), "fill:close");
        self.sheet(b, &words::save_title(EN))
            .ready(vec![
                card.into_block(),
                blocks::facts(facts),
                blocks::action_stack(vec![save, not_now]),
            ])
            .build()
    }

    fn choose(&self, b: &mut Build<'_>, logins: &[Login]) -> wire::Room {
        let (title, mut content, mut keys) = match logins {
            [one] => (
                fill(&words::save_change_title(EN), &[("title", &one.title)]),
                vec![login_card(b, one)],
                vec![primary(
                    b,
                    "save/change",
                    &words::save_change(EN),
                    &format!("save:over:{}", one.item_id),
                )],
            ),
            _ => {
                let rows: Vec<_> = logins
                    .iter()
                    .map(|login| login_row(b, login, "save:over:").into_block())
                    .collect();
                (
                    words::save_which_title(EN),
                    vec![
                        blocks::section(&mut b.sel, "section/which", "")
                            .blocks(rows)
                            .into_block(),
                    ],
                    Vec::new(),
                )
            }
        };
        content.push(blocks::footnote(&words::save_change_body(EN)));
        let mut as_new = blocks::action(
            &mut b.sel,
            "save/new",
            &words::save_as_new(EN),
            "",
            Handler::Tag("save:new".to_owned()),
        );
        as_new.quiet = true;
        keys.push(as_new);
        keys.push(quiet(
            b,
            "save/not-now",
            &words::fill_not_now(EN),
            "fill:close",
        ));
        content.push(blocks::action_stack(keys));
        self.sheet(b, &title).ready(content).build()
    }

    fn passkey_new(
        &self,
        b: &mut Build<'_>,
        place: &Place,
        site_name: &str,
        user_name: &str,
        backup: Option<Backup>,
    ) -> wire::Room {
        let first = match backup {
            Some(Backup::Off) => Some(words::passkey_backup_off(EN)),
            Some(Backup::Stopped) => Some(words::passkey_backup_stopped(EN)),
            _ => None,
        };
        if let Some(first) = first {
            let not_now = quiet(b, "passkey/not-now", &words::fill_not_now(EN), "fill:close");
            return self
                .sheet(b, &words::passkey_new_title(EN))
                .ready(vec![
                    blocks::explained(
                        blocks::glyph("Backup", "app.locker"),
                        &first,
                        &words::passkey_backup_why(EN),
                        None,
                    ),
                    blocks::action_stack(vec![not_now]),
                ])
                .build();
        }
        let site = place.shown();
        let named = if site_name.is_empty() {
            &site
        } else {
            site_name
        };
        let mut facts = vec![blocks::fact(
            &words::passkey_website(EN),
            &site,
            wire::RoomFactKind::Text,
        )];
        if !user_name.is_empty() {
            facts.push(blocks::fact(
                &words::passkey_account(EN),
                user_name,
                wire::RoomFactKind::Text,
            ));
        }
        let create = primary(
            b,
            "passkey/create",
            &words::passkey_create(EN),
            "passkey:create",
        );
        let not_now = quiet(b, "passkey/not-now", &words::fill_not_now(EN), "fill:close");
        let kept = if backup.is_some() || backs_up(b.door) {
            words::passkey_kept_backup(EN)
        } else {
            words::passkey_kept(EN)
        };
        self.sheet(b, &words::passkey_new_title(EN))
            .ready(vec![
                blocks::prose(&fill(&words::passkey_new_body(EN), &[("site", named)])),
                blocks::facts(facts),
                blocks::action_stack(vec![create, not_now]),
                blocks::footnote(&kept),
            ])
            .build()
    }

    fn passkeys(
        &mut self,
        b: &mut Build<'_>,
        desk: &Desk,
        place: &Place,
        password_too: bool,
    ) -> wire::Room {
        let held = match desk.passkeys(&self.id) {
            Ok(held) => held,
            Err(refusal) => {
                return self.said(b, &sentence(&refusal, &words::passkey_use_failed(EN)));
            }
        };
        let title = fill(&words::passkey_use_title(EN), &[("site", &place.name())]);
        let instead = password_too.then(|| {
            quiet(
                b,
                "passkey/password",
                &words::passkey_password(EN),
                "passkey:password",
            )
        });
        let Some(first) = held.first() else {
            self.passkey = None;
            let none = blocks::empty(
                blocks::glyph("Lock", "app.locker"),
                &fill(&words::passkey_none(EN), &[("site", &place.shown())]),
                instead,
            );
            return self.sheet(b, &title).ready(vec![none]).build();
        };
        if !self
            .passkey
            .as_ref()
            .is_some_and(|chosen| held.iter().any(|one| one.passkey_id == *chosen))
        {
            self.passkey = Some(first.passkey_id.clone());
        }
        let rows: Vec<_> = held
            .iter()
            .take(MOST_ROWS)
            .map(|passkey| {
                let used = passkey.last_used_at.as_deref().map_or_else(
                    || words::passkey_never_used(EN),
                    |at| {
                        fill(
                            &words::passkey_used(EN),
                            &[("day", &super::said::day_in_line(EN, b.door, at))],
                        )
                    },
                );
                let account = if passkey.account.is_empty() {
                    words::passkey_no_name(EN)
                } else {
                    passkey.account.clone()
                };
                blocks::row(
                    &mut b.sel,
                    &format!("passkey/{}", passkey.passkey_id),
                    &account,
                    Handler::Tag(format!("passkey:pick:{}", passkey.passkey_id)),
                )
                .meta(&used)
                .selected(self.passkey.as_deref() == Some(passkey.passkey_id.as_str()))
                .into_block()
            })
            .collect();
        let mut keys = vec![primary(
            b,
            "passkey/sign-in",
            &words::passkey_sign_in(EN),
            "passkey:sign-in",
        )];
        keys.extend(instead);
        let accounts = blocks::section(&mut b.sel, "section/passkeys", &place.shown())
            .blocks(rows)
            .into_block();
        self.sheet(b, &title)
            .ready(vec![accounts, blocks::action_stack(keys)])
            .build()
    }

    fn close(&mut self, desk: &Desk) -> Outcome {
        desk.end(&self.id);
        self.done(Fill::Ended(wire::ShellFillEnded::default()))
    }

    fn done(&mut self, answer: Fill) -> Outcome {
        self.stage = Stage::Done;
        self.shown = false;
        Outcome::effect(
            "fill:answered",
            wire::shell_effect::Kind::FillAnswer(wire::ShellFillAnswer {
                answer: Some(answer),
            }),
        )
    }

    fn give(&mut self, desk: &Desk, item_id: &str, agreed: bool) -> Outcome {
        match desk.fill(&self.id, item_id, agreed) {
            Ok(Filled::Ready(login)) => self.done(Fill::Login(login)),
            Ok(Filled::AskFirst(login)) => {
                self.stage = Stage::Elsewhere(login);
                Outcome::default()
            }
            Err(refusal) => {
                self.stage = Stage::Asked;
                refuse(&refusal, &words::fill_failed(EN))
            }
        }
    }

    fn keep(&mut self, desk: &Desk, how: &Keep) -> Outcome {
        match desk.save(&self.id, how) {
            Ok(Kept::Saved | Kept::Already) => self.done(Fill::Saved(wire::ShellFillSaved {})),
            Ok(Kept::Choose(logins)) => {
                self.stage = Stage::Choose(logins);
                Outcome::default()
            }
            Err(refusal) => refuse(&refusal, &words::save_failed(EN)),
        }
    }

    /// The owner was checked for this page: do what it was asked for.
    fn opened(&mut self, desk: &Desk, about: &About) -> Outcome {
        match about {
            About::Fill { all, .. } => {
                if *all {
                    return Outcome::default();
                }
                match desk.logins(&self.id) {
                    Ok(logins) => match logins.here.as_slice() {
                        [only] => self.give(desk, &only.item_id, false),
                        _ => Outcome::default(),
                    },
                    Err(refusal) => refuse(&refusal, &words::fill_failed(EN)),
                }
            }
            About::Save { .. } => self.keep(desk, &Keep::Decide),
            About::PasskeyNew { .. } => match desk.make_passkey(&self.id) {
                Ok(Made::Ready(made)) => self.done(Fill::PasskeyMade(made)),
                Ok(Made::Already) => {
                    self.done(Fill::Ended(wire::ShellFillEnded { already_here: true }))
                }
                Ok(Made::BackUpFirst(_)) => Outcome::default(),
                Err(refusal) => refuse(&refusal, &words::passkey_new_failed(EN)),
            },
            About::PasskeyUse { .. } => Outcome::default(),
        }
    }

    fn heard(&mut self, desk: &Desk, about: &About, answer: Option<&Answer>) -> Outcome {
        match answer {
            Some(Answer::Owner(owner)) if owner.cancelled => {}
            Some(Answer::Failed(failed)) if failed.cancelled => {}
            Some(Answer::Owner(owner)) if owner.no_passcode => {
                return self.unknown(about, words::wall_no_passcode(EN));
            }
            Some(Answer::Owner(owner)) if owner.passed => {
                self.failure.clear();
                return match desk.open(&self.id) {
                    Ok(()) => self.opened(desk, about),
                    Err(refusal) => refuse(&refusal, &words::open_failed(EN)),
                };
            }
            Some(Answer::Owner(_)) => {
                if let Err(refusal) = desk.refused(&self.id) {
                    return refuse(&refusal, &words::wall_unlock_failed(EN));
                }
                return self.unknown(about, words::wall_unlock_failed(EN));
            }
            _ => return Outcome::refuse(&words::wall_unlock_failed(EN)),
        }
        Outcome::default()
    }

    /// Said on the wall where there is one, and else in the status line.
    fn unknown(&mut self, about: &About, sentence: String) -> Outcome {
        if matches!(about, About::Fill { .. } | About::PasskeyUse { .. }) {
            self.failure = sentence;
            Outcome::default()
        } else {
            Outcome::refuse(&sentence)
        }
    }

    fn check(&mut self, about: &About) -> Outcome {
        self.checked = true;
        self.failure.clear();
        owner_check(
            UNLOCK,
            match about {
                About::Fill { .. } => words::fill_reason(EN),
                About::Save { .. } => words::save_reason(EN),
                About::PasskeyNew { .. } => words::passkey_new_reason(EN),
                About::PasskeyUse { .. } => words::passkey_use_reason(EN),
            },
        )
    }
}

impl RoomScreen for FillRoom {
    fn key(&self) -> String {
        format!("{ROOM}{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if matches!(self.stage, Stage::Done) {
            return self.sheet(b, &words::title(EN)).loading().build();
        }
        let held = b
            .door
            .locker_fill()
            .and_then(|desk| desk.view(&self.id).map(|view| (desk, view)));
        let Some((
            desk,
            View {
                place,
                about,
                opened,
            },
        )) = held
        else {
            let sentence = match self.id.as_str() {
                NOT_READY => words::fill_not_ready(EN),
                OFF => words::fill_off(EN),
                _ => words::fill_closed(EN),
            };
            return self.said(b, &sentence);
        };
        match (&self.stage, &about) {
            (Stage::Choose(logins), About::Save { .. }) => self.choose(b, logins),
            (_, About::Save { username }) => self.save(b, &desk, &place, username),
            (
                _,
                About::PasskeyNew {
                    site_name,
                    user_name,
                    backup,
                    ..
                },
            ) => self.passkey_new(b, &place, site_name, user_name, *backup),
            (_, About::Fill { .. } | About::PasskeyUse { .. }) if !opened => {
                self.wall(b, &desk, &place.shown())
            }
            (_, About::PasskeyUse { password_too, .. }) => {
                self.passkeys(b, &desk, &place, *password_too)
            }
            (Stage::Elsewhere(login), About::Fill { .. }) => self.elsewhere(b, login, &place),
            (_, About::Fill { .. }) => self.pick(b, &desk, &place.shown()),
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(self.stage, Stage::Done) {
            return Outcome::default();
        }
        if tag == SCREEN_LOCK {
            return screen_lock_settings(tag, input);
        }
        let Some(desk) = e.door.locker_fill() else {
            return Outcome::default();
        };
        if tag == "fill:close" {
            return self.close(&desk);
        }
        let Some(View { about, .. }) = desk.view(&self.id) else {
            return Outcome::default();
        };
        if let (UNLOCK, Input::Effect(result)) = (tag, input) {
            return self.heard(&desk, &about, result.outcome.as_ref());
        }
        if !matches!(input, Input::Tap) {
            return Outcome::default();
        }
        if let Some(item_id) = tag.strip_prefix("fill:login:") {
            return self.give(&desk, item_id, false);
        }
        if let Some(item_id) = tag.strip_prefix("save:over:") {
            return self.keep(&desk, &Keep::Over(item_id.to_owned()));
        }
        if let Some(passkey_id) = tag.strip_prefix("passkey:pick:") {
            self.passkey = Some(passkey_id.to_owned());
            return Outcome::default();
        }
        match tag {
            "fill:check" | "save:save" | "passkey:create" => self.check(&about),
            "fill:anyway" => match std::mem::take(&mut self.stage) {
                Stage::Elsewhere(login) => self.give(&desk, &login.item_id, true),
                _ => Outcome::default(),
            },
            "fill:back" => {
                self.stage = Stage::Asked;
                Outcome::default()
            }
            "save:show" => {
                self.shown = !self.shown;
                Outcome::default()
            }
            "save:new" => self.keep(&desk, &Keep::AsNew),
            "passkey:sign-in" => {
                let Some(passkey_id) = self.passkey.clone() else {
                    return Outcome::default();
                };
                match desk.sign_in(&self.id, &passkey_id) {
                    Ok(signed) => self.done(Fill::PasskeySigned(signed)),
                    Err(refusal) => refuse(&refusal, &words::passkey_use_failed(EN)),
                }
            }
            "passkey:password" => match desk.use_password(&self.id) {
                Ok(()) => Outcome::default(),
                Err(refusal) => refuse(&refusal, &words::fill_failed(EN)),
            },
            _ => Outcome::default(),
        }
    }

    fn clear_ephemeral(&mut self) {
        self.shown = false;
    }
}

fn primary(b: &mut Build<'_>, id: &str, label: &str, tag: &str) -> wire::RoomAction {
    wire::RoomAction {
        primary: true,
        ..blocks::action(&mut b.sel, id, label, "", Handler::Tag(tag.to_owned()))
    }
}

fn quiet(b: &mut Build<'_>, id: &str, label: &str, tag: &str) -> wire::RoomAction {
    wire::RoomAction {
        link: true,
        ..blocks::action(&mut b.sel, id, label, "", Handler::Tag(tag.to_owned()))
    }
}

fn login_row(b: &mut Build<'_>, login: &Login, tag: &str) -> blocks::Row {
    blocks::row(
        &mut b.sel,
        &format!("login/{}", login.item_id),
        &login.title,
        Handler::Tag(format!("{tag}{}", login.item_id)),
    )
    .mark(item_mark(&login.title))
    .meta(&login.account)
}

fn login_card(b: &mut Build<'_>, login: &Login) -> wire::RoomBlock {
    let row = blocks::still_row(
        &mut b.sel,
        &format!("login/{}", login.item_id),
        &login.title,
    )
    .mark(item_mark(&login.title))
    .meta(&login.account)
    .into_block();
    blocks::section(&mut b.sel, "section/which", "")
        .block(row)
        .into_block()
}

fn backs_up(door: &dyn Door) -> bool {
    super::shell::status_of(door).is_ok_and(|status| status.last_snapshot_ms.is_some())
}

fn sentence(refusal: &Refusal, otherwise: &str) -> String {
    match refusal {
        Refusal::Ended | Refusal::Closed => words::fill_closed(EN),
        Refusal::NotReady => words::fill_not_ready(EN),
        Refusal::Gone => words::fill_gone(EN),
        Refusal::Damaged => words::fill_damaged(EN),
        Refusal::Nothing => words::fill_nothing(EN),
        Refusal::Core(error) => {
            tracing::debug!(%error, "the core refused a fill");
            otherwise.to_owned()
        }
    }
}

fn refuse(refusal: &Refusal, otherwise: &str) -> Outcome {
    Outcome::refuse(&sentence(refusal, otherwise))
}
