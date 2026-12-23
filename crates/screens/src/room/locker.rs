use super::mint_uuid_v7;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, locker as reads};
use centraid_domain::read::Args;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

use super::blocks::{self, Confirm, glyph};
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, calendar, fill, home as home_words, locker as words, people, shared};
use centraid_vault::commands::locker::schema::is_month_key;
use centraid_vault::commands::locker::{
    BuiltIn, FIELD_KINDS, ITEM_TYPES, URL_MATCH_MODES, expiry_display, field_id_of,
};
use centraid_vault::lookups::LockerType;

pub const LOCKER: &str = "locker";
pub const NEW_ITEM: &str = "locker/new";
pub const ALERTS: &str = "locker/alerts";
pub const TRASH: &str = "locker/trash";
pub const EXPORT: &str = "locker/export";

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 200;

fn committed_pop(done: super::door::Done, sentence: &str) -> Outcome {
    if !done.supersedes_undo {
        return Outcome::pop();
    }
    let mut outcome = Outcome::done(sentence, done.undo);
    outcome.nav = super::screen::Nav::Pop;
    outcome
}

fn stored_date(value: &str) -> String {
    if value.len() == 7 {
        return expiry_display(value).unwrap_or_else(|| value.to_owned());
    }
    match (value.get(..10), value.get(..4)) {
        (Some(day), Some(year)) => fill(
            &words::item_day_year(EN),
            &[
                ("day", &crate::kit::civil::short_date(EN, day)),
                ("year", year),
            ],
        ),
        _ => value.to_owned(),
    }
}

fn reminds(field_key: Option<&str>) -> bool {
    field_key.is_none_or(|key| matches!(key, "expiry" | "expires"))
}

fn date_entry(b: &mut Build<'_>, name: &str, label: &str, value: &str) -> wire::RoomField {
    form::moment(
        &mut b.sel,
        b.door.hour_cycle(),
        name,
        label,
        wire::RoomMoment {
            kind: wire::RoomMomentKind::Day as i32,
            value: value.to_owned(),
            display: if value.is_empty() {
                String::new()
            } else {
                stored_date(value)
            },
            clearable: true,
            ..wire::RoomMoment::default()
        },
    )
    .hint(&calendar::quick_choose_date(EN))
    .build()
}

fn remind_toggle(b: &mut Build<'_>, name: &str, on: bool) -> wire::RoomField {
    form::toggle(&mut b.sel, name, &people::remind_me(EN), on)
        .hint(&super::reminders::alert_label(0, true, b.door.hour_cycle()))
        .build()
}

fn field_reminders(b: &mut Build<'_>, item_id: &str) -> BTreeMap<String, Vec<String>> {
    let mut reminders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Ok(answer) = b.run(
        &reads::FIELD_REMINDERS,
        &Args::new().text("item_id", item_id),
    ) {
        for row in answer.rows {
            reminders.entry(row.field_id).or_default().push(row.id);
        }
    }
    reminders
}

fn set_field_reminder(
    e: &mut Event<'_>,
    item_id: &str,
    field_id: &str,
    held: &[String],
    wanted: bool,
) -> Result<(), String> {
    if wanted && held.is_empty() {
        e.door
            .act(&Act::new(
                "reminder.add",
                json!({ "entity_id": item_id, "field_id": field_id, "offset_min": 0 }),
            ))
            .map_err(|refused| refused.0)?;
    }
    if !wanted {
        for id in held {
            e.door
                .act(&Act::new("reminder.remove", json!({ "id": id })))
                .map_err(|refused| refused.0)?;
        }
    }
    Ok(())
}

fn own_dates(own: &OwnFields) -> impl Iterator<Item = &BuiltIn> {
    own.before
        .iter()
        .chain(&own.after)
        .filter(|field| field.kind == "date" && reminds(Some(field.key)))
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(LOCKER, || Box::new(LockerItemsRoom::locked()))
        .exact(NEW_ITEM, || Box::new(LockerItemForm::new_item()))
        .exact(ALERTS, || Box::new(ExpiryAlertsRoom))
        .exact(TRASH, || Box::new(LockerTrash::default()))
        .exact(EXPORT, || Box::new(LockerExport))
        .exact("locker/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("locker/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key.strip_prefix("locker/item/") {
                if let Some(id) = rest.strip_suffix("/field/new") {
                    return Some(Box::new(AddFieldForm::new(id.to_owned())));
                }
                if let Some((item_id, field_id)) = rest.split_once("/field/")
                    && let Some(field_id) = field_id.strip_suffix("/edit")
                {
                    return Some(Box::new(AddFieldForm::edit(
                        item_id.to_owned(),
                        field_id.to_owned(),
                    )));
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(LockerItemForm::edit_item(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/type") {
                    return Some(Box::new(ChangeTypeRoom::new(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/fields") {
                    return Some(Box::new(LockerFieldsRoom::new(id.to_owned())));
                }
                if let Some((item_id, passkey_id)) = rest.split_once("/passkey/")
                    && let Some(passkey_id) = passkey_id.strip_suffix("/rename")
                {
                    return Some(Box::new(PasskeyRenameForm::new(
                        item_id.to_owned(),
                        passkey_id.to_owned(),
                    )));
                }
                if let Some((id, seq)) = rest.rsplit_once("/versions/")
                    && let Ok(seq) = seq.parse::<i64>()
                {
                    return Some(Box::new(LockerVersionPreviewRoom {
                        id: id.to_owned(),
                        seq,
                        live_revision_seq: None,
                        revealed: BTreeMap::new(),
                        reveal_targets: std::collections::BTreeSet::new(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/versions") {
                    return Some(Box::new(EarlierVersionsRoom { id: id.to_owned() }));
                }
                return Some(Box::new(LockerDetailRoom::new(rest.to_owned())));
            }
            None
        }))
}

fn type_label(code: &str) -> String {
    match LockerType::parse(code) {
        Some(LockerType::Login) => words::type_login(EN),
        Some(LockerType::Card) => words::type_card(EN),
        Some(LockerType::Note) => words::type_note(EN),
        Some(LockerType::Identity) => words::type_identity(EN),
        Some(LockerType::Wifi) => words::type_wifi(EN),
        Some(LockerType::Password) => words::type_password(EN),
        Some(LockerType::SshKey) => words::type_ssh_key(EN),
        Some(LockerType::ApiCredential) => words::type_api_credential(EN),
        Some(LockerType::Passport) => words::type_passport(EN),
        Some(LockerType::BankAccount) => words::type_bank_account(EN),
        Some(LockerType::DrivingLicence) => words::type_driving_licence(EN),
        Some(LockerType::SoftwareLicence) => words::type_software_licence(EN),
        Some(LockerType::CryptoWallet) => words::type_crypto_wallet(EN),
        Some(LockerType::Membership) => words::type_membership(EN),
        Some(LockerType::Document) => words::type_document(EN),
        None => code.to_owned(),
    }
}

fn field_kind_label(kind: &str) -> String {
    match kind {
        "url" => words::field_kind_url(EN),
        "date" => words::field_kind_date(EN),
        "sealed" => words::field_kind_sealed(EN),
        "otp" => words::field_kind_otp(EN),
        _ => words::field_kind_text(EN),
    }
}

fn match_mode_label(mode: &str) -> String {
    match mode {
        "domain" => words::match_mode_domain(EN),
        "host" => words::match_mode_host(EN),
        "starts_with" => words::match_mode_starts_with(EN),
        "exact" => words::match_mode_exact(EN),
        "regex" => words::match_mode_regex(EN),
        "never" => words::match_mode_never(EN),
        _ => words::match_mode_default(EN),
    }
}

fn match_mode_options(current: Option<&str>) -> Vec<wire::RoomOption> {
    let selected = current.unwrap_or("");
    std::iter::once("")
        .chain(URL_MATCH_MODES)
        .map(|code| blocks::option(code, &match_mode_label(code), selected == code))
        .collect()
}

/// The address a login's website opens at: `https://` unless it names its own web scheme.
fn website(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() || address.contains(char::is_whitespace) {
        return None;
    }
    let lower = address.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(address.to_owned());
    }
    if address.contains("://") || !address.contains('.') {
        return None;
    }
    Some(format!("https://{address}"))
}

fn clipboard_clear(door: &dyn super::door::Door) -> wire::shell_effect::Kind {
    wire::shell_effect::Kind::ClipboardCopy(wire::ShellClipboardCopy {
        sealed: true,
        owner_vault_id: door.vault_id(),
        clear_owned: true,
        ..wire::ShellClipboardCopy::default()
    })
}

pub(super) fn clipboard_copy(door: &dyn super::door::Door, text: &str) -> wire::shell_effect::Kind {
    wire::shell_effect::Kind::ClipboardCopy(wire::ShellClipboardCopy {
        text: text.to_owned(),
        sealed: true,
        lease_s: 30,
        owner_vault_id: door.vault_id(),
        ..wire::ShellClipboardCopy::default()
    })
}

fn locker_band(
    sel: &mut Sel,
    active_tab: &str,
    allow_search: bool,
    allow_lock: bool,
) -> wire::RoomBand {
    let tabs = vec![frame::tab(
        sel,
        "tab/items",
        &words::tab_items(EN),
        "Key",
        active_tab == LOCKER,
    )];
    let mut more_items = vec![super::more::row(
        sel,
        "more/alerts",
        &words::more_alerts(EN),
        &words::more_alerts_meta(EN),
        "Bell",
        Handler::Open(ALERTS.to_owned()),
    )];
    if allow_lock {
        let mut lock = super::more::row(
            sel,
            "more/lock",
            &words::lock_action(EN),
            &words::more_lock_meta(EN),
            "Lock",
            Handler::Tag("locker:lock".to_owned()),
        );
        lock.chevron = false;
        more_items.push(lock);
        more_items.push(super::more::row(
            sel,
            "more/export",
            &shared::export_entry(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ));
    }
    more_items.push(super::more::trash(sel, Handler::Open(TRASH.to_owned())));
    let more_menu = super::more::sheet(sel, &words::title(EN), Vec::new(), more_items);
    let search_handler = allow_search.then_some(Handler::SearchOpen);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        search_handler,
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn handle_band_nav(tag: &str) -> Option<Outcome> {
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/items" => Some(Outcome::replace(LOCKER)),
        _ => None,
    }
}

fn lock_outcome(e: &Event<'_>) -> Outcome {
    if e.door.locker_lock().is_err() {
        return Outcome::refuse(&words::wall_unlock_failed(EN));
    }
    Outcome::replace(LOCKER).and_effect("locker:clipboard_clear", clipboard_clear(e.door))
}

fn item_row(
    sel: &mut Sel,
    item: &reads::LockerItemSummary,
    selecting: bool,
    selected: bool,
) -> wire::RoomBlock {
    let id = &item.id;
    let starred = item.starred_at.is_some();
    let star_act = if starred {
        Act::new(
            "flag.clear/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    } else {
        Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    };
    let mut trash_item = blocks::menu_item(
        sel,
        &format!("row/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash_item.destructive = true;
    let menu = blocks::menu(
        &format!("row/{id}/menu"),
        vec![blocks::menu_section(
            "",
            vec![
                blocks::menu_item(
                    sel,
                    &format!("row/{id}/menu/open"),
                    &shared::kit_open(EN),
                    Handler::Open(format!("locker/item/{id}")),
                ),
                blocks::menu_item(
                    sel,
                    &format!("row/{id}/menu/edit"),
                    &words::item_menu_edit(EN),
                    Handler::Open(format!("locker/item/{id}/edit")),
                ),
                blocks::menu_item(
                    sel,
                    &format!("row/{id}/menu/type"),
                    &words::item_change_type(EN),
                    Handler::Open(format!("locker/item/{id}/type")),
                ),
                blocks::menu_item(
                    sel,
                    &format!("row/{id}/menu/star"),
                    &if starred {
                        words::item_menu_unstar(EN)
                    } else {
                        words::item_menu_star(EN)
                    },
                    Handler::Act(star_act),
                ),
                blocks::menu_item(
                    sel,
                    &format!("row/{id}/menu/select"),
                    &words::menu_select(EN),
                    Handler::SelectWith(id.to_owned()),
                ),
                trash_item,
            ],
        )],
        sel,
    );
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("locker/item/{id}"))
    };
    let expires = item
        .card_expiry
        .as_deref()
        .map(|date| fill(&words::card_expires(EN), &[("date", &stored_date(date))]));
    let meta = match item
        .username
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or(expires)
    {
        Some(detail) => format!("{} · {detail}", type_label(&item.item_type)),
        None => type_label(&item.item_type),
    };
    let mut row = blocks::row(sel, &format!("row/{id}"), &item.title, tap)
        .mark(blocks::initials_mark(&initial_of(&item.title), "", false))
        .meta(&meta)
        .selected(selected)
        .chevron();
    if item.has_code {
        row = row.chip(blocks::chip(&words::chip_code(EN), wire::RoomTone::Neutral));
    }
    if !selecting {
        row = row.menu(menu).swipe(
            sel,
            &format!("row/{id}/swipe"),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
        );
    }
    if item.compromised {
        row = row.chip(blocks::chip(
            &words::chip_compromised(EN),
            wire::RoomTone::Warning,
        ));
    }
    row.into_block()
}

fn selection_actions(sel: &mut Sel, ids: &[String], unstar: bool) -> Vec<wire::RoomMenuItem> {
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        super::selecting::act(ids, Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    vec![
        blocks::menu_item(
            sel,
            "selection/organize",
            &shared::organize(EN),
            super::selecting::page(ids, super::organize::route),
        ),
        blocks::menu_item(
            sel,
            "selection/star",
            &if unstar {
                words::item_menu_unstar(EN)
            } else {
                words::item_menu_star(EN)
            },
            super::selecting::act(
                ids,
                Act::new(
                    if unstar {
                        "flag.clear/starred"
                    } else {
                        "flag.set/starred"
                    },
                    json!({ "flag": "starred", "ids": ids }),
                ),
            ),
        ),
        trash,
    ]
}

struct LockerItemsRoom {
    filter_type: Option<String>,
    loaded: usize,
    unlock_failure: String,
    forced_wall: bool,
}

impl LockerItemsRoom {
    fn locked() -> Self {
        Self {
            filter_type: None,
            loaded: 50,
            unlock_failure: String::new(),
            forced_wall: false,
        }
    }

    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

impl RoomScreen for LockerItemsRoom {
    fn key(&self) -> String {
        LOCKER.to_owned()
    }

    fn force_locked_wall(&mut self) {
        self.forced_wall = true;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.forced_wall || !b.door.locker_unlocked() {
            let persisted_failure = b
                .door
                .locker_failed_unlocks()
                .ok()
                .filter(|(count, _)| *count > 0)
                .map(|(count, at)| {
                    let at = at
                        .map(|at| super::said::moment(EN, b.door, &at))
                        .unwrap_or_default();
                    fill(
                        &words::wall_failed(EN),
                        &[("count", &count.to_string()), ("at", &at)],
                    )
                });
            let failure = match (persisted_failure, self.unlock_failure.as_str()) {
                (Some(persisted), "") => persisted,
                (Some(persisted), latest) => format!("{persisted}\n{latest}"),
                (None, latest) => latest.to_owned(),
            };
            let (wall_body, wall_unlock, wall_icon) = match b.door.biometry().as_str() {
                "fingerprint" | "touch" => (
                    words::wall_body_fingerprint(EN),
                    words::wall_unlock_fingerprint(EN),
                    "Fingerprint",
                ),
                "optic" => (
                    words::wall_body_optic(EN),
                    words::wall_unlock_optic(EN),
                    "ScanFace",
                ),
                "passcode" => (
                    words::wall_body_passcode(EN),
                    words::wall_unlock_passcode(EN),
                    "Lock",
                ),
                _ => (words::wall_body(EN), words::wall_unlock(EN), "ScanFace"),
            };
            let unlock = blocks::action(
                &mut b.sel,
                "wall/unlock",
                &wall_unlock,
                wall_icon,
                Handler::Tag("locker:unlock".to_owned()),
            );
            let first_use = !first::holds(b, "locker_item");
            let wall = if first_use {
                let confirm = wire::RoomAction {
                    label: home_words::locker_step_one_action(EN),
                    icon: String::new(),
                    ..unlock
                };
                blocks::wall(
                    &home_words::locker_step_one_title(EN),
                    &home_words::locker_step_one_body(EN),
                    "",
                    confirm,
                    &failure,
                )
            } else {
                blocks::wall(
                    &words::wall_title(EN),
                    &wall_body,
                    &words::wall_relock(EN),
                    unlock,
                    &failure,
                )
            };
            let mut content = Vec::new();
            if first_use {
                content.push(blocks::steps(2, 1, &home_words::locker_step_one(EN)));
            }
            content.push(wall);
            return room(wire::RoomKind::AppPlace, LOCKER)
                .title(&words::title(EN))
                .secure()
                .band(locker_band(&mut b.sel, LOCKER, false, false))
                .ready(content)
                .build();
        }

        let page = match &self.filter_type {
            Some(shared) if shared == "shared" => b.reload(&reads::ITEMS, &Args::new(), 500),
            Some(every) if every == "codes" || every == "all" => {
                b.reload(&reads::ITEMS, &Args::new(), self.page_size())
            }
            Some(item_type) => b.reload(
                &reads::ITEMS_BY_TYPE,
                &Args::new().text("item_type", item_type),
                self.page_size(),
            ),
            None => b.reload(&reads::ITEMS, &Args::new(), self.page_size()),
        };
        let page = match page {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, LOCKER)
                    .title(&words::title(EN))
                    .secure()
                    .band(locker_band(&mut b.sel, LOCKER, true, true))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        // Search only unlocked, indexed plaintext metadata. Never query the index from the wall.
        let term = b.ui.search_term().trim().to_owned();
        if !term.is_empty()
            && let Err(sentence) = super::search_view::load(b.ui, b.door, &["locker_item"], &term)
        {
            return room(wire::RoomKind::AppPlace, LOCKER)
                .title(&words::title(EN))
                .secure()
                .band(locker_band(&mut b.sel, LOCKER, true, true))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let searching = !term.is_empty();
        // REUSE IS COMPUTED HERE AND NOWHERE ELSE: the core compares the opened passwords in memory
        // while Locker is open, and what comes back is item ids. Nothing is indexed or stored, and
        // when none share a password nothing is said.
        let shared_ids: Vec<String> = if searching
            || self.filter_type.is_some() && self.filter_type.as_deref() != Some("shared")
        {
            Vec::new()
        } else {
            b.door.locker_shared_password_items().unwrap_or_default()
        };
        let filtered: Vec<&reads::LockerItemSummary> = if searching {
            Vec::new()
        } else {
            page.rows
                .iter()
                .filter(|item| self.filter_type.as_deref() != Some("codes") || item.has_code)
                .filter(|item| {
                    self.filter_type.as_deref() != Some("shared") || shared_ids.contains(&item.id)
                })
                .collect()
        };

        let filtered_empty_first = filtered.is_empty()
            && term.is_empty()
            && self
                .filter_type
                .as_deref()
                .is_none_or(|filter| filter == "all");
        b.ui.list(
            filtered
                .iter()
                .filter(|item| self.filter_type.is_some() || item.starred_at.is_some())
                .map(|item| item.id.clone()),
        );
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let blocks_out = if searching {
            let found = super::search_view::rows(&mut b.sel, b.ui, selecting);
            if found.is_empty() && !b.ui.search_pending && !b.ui.search_indexing {
                vec![blocks::empty(
                    glyph("Search", "app.locker"),
                    &words::empty_search_title(EN),
                    &fill(&words::empty_search_body(EN), &[("term", &term)]),
                    None,
                )]
            } else {
                found
            }
        } else if filtered.is_empty() {
            let mut first = vec![blocks::empty_hinted(
                glyph("Lock", "app.locker"),
                &home_words::locker_step_two_title(EN),
                &home_words::locker_step_two_body(EN),
                blocks::action(
                    &mut b.sel,
                    "empty/add",
                    &words::item_add(EN),
                    "Plus",
                    Handler::Open(NEW_ITEM.to_owned()),
                ),
            )];
            if filtered_empty_first {
                first.insert(0, blocks::steps(2, 2, &home_words::locker_step_two(EN)));
            }
            first
        } else {
            let mut out = Vec::new();
            if let Ok(counts) = b.run(&reads::COUNTS, &Args::new())
                && let Some(counts) = counts.rows.into_iter().next()
            {
                out.push(super::locker_tiles::grid(&mut b.sel, EN, counts, TRASH));
            }
            if self.filter_type.is_none() && !shared_ids.is_empty() {
                out.push(
                    blocks::row(
                        &mut b.sel,
                        "row/shared",
                        &fill(
                            &words::shared_passwords(EN),
                            &[("n", &shared_ids.len().to_string())],
                        ),
                        Handler::Tag("type:shared".to_owned()),
                    )
                    .mark(blocks::glyph_mark("Key", "app.locker"))
                    .chevron()
                    .into_block(),
                );
            }
            if self.filter_type.is_none() {
                // Home is the tiles and Starred; every item is one tap away under All.
                let starred_rows = b
                    .reload(&reads::STARRED, &Args::new(), 50)
                    .map(|answer| answer.rows)
                    .unwrap_or_default();
                if !starred_rows.is_empty() {
                    let rows: Vec<wire::RoomBlock> = starred_rows
                        .iter()
                        .map(|item| item_row(&mut b.sel, item, selecting, b.ui.is_picked(&item.id)))
                        .collect();
                    out.push(
                        blocks::section(&mut b.sel, "section/starred", &words::tab_starred(EN))
                            .count_label(&words::starred_note(EN))
                            .blocks(rows)
                            .into_block(),
                    );
                }
            } else {
                let rows: Vec<wire::RoomBlock> = filtered
                    .iter()
                    .map(|item| item_row(&mut b.sel, item, selecting, b.ui.is_picked(&item.id)))
                    .collect();
                let heading = if self.filter_type.as_deref() == Some("shared") {
                    words::shared_passwords_title(EN)
                } else {
                    words::tab_items(EN)
                };
                let mut section =
                    blocks::section(&mut b.sel, "section/items", &heading).blocks(rows);
                if page.next.is_some() {
                    section = section.next_page(&mut b.sel, "section/items/next");
                }
                out.push(section.into_block());
            }
            out
        };

        let selected_count = words::selected_count(EN, picked.len() as u64);
        let selection = selection_actions(&mut b.sel, &picked, false);

        room(wire::RoomKind::AppPlace, LOCKER)
            .title(&words::title(EN))
            .subtitle(&words::unlocked_subtitle(EN))
            .secure()
            .key(
                &mut b.sel,
                "key/lock",
                wire::RoomKeyRole::Tool,
                "Lock",
                &words::lock_now(EN),
                Handler::Tag("locker:lock".to_owned()),
            )
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::item_add(EN),
                Handler::Open(NEW_ITEM.to_owned()),
            )
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &selected_count, selection)
            .band(locker_band(&mut b.sel, LOCKER, true, true))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(tag) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if tag == "more:export" {
            return Outcome::push(EXPORT);
        }
        if tag == "locker:lock" {
            return lock_outcome(e);
        }
        if tag == "locker:unlock" {
            if let Input::Effect(result) = input {
                return match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.cancelled => {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.no_passcode => {
                        self.unlock_failure = words::wall_no_passcode(EN);
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.passed => {
                        match e.door.locker_unlock() {
                            Ok((cleared, _)) => {
                                self.forced_wall = false;
                                self.unlock_failure.clear();
                                if cleared > 0 {
                                    Outcome::say(&fill(
                                        &words::wall_unlock_cleared(EN),
                                        &[("count", &cleared.to_string())],
                                    ))
                                } else {
                                    Outcome::default()
                                }
                            }
                            Err(_) => Outcome::refuse(&words::wall_unlock_failed(EN)),
                        }
                    }
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled =>
                    {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(_)) => {
                        match e.door.locker_unlock_failed() {
                            Ok(_) => {
                                self.unlock_failure = words::wall_unlock_failed(EN);
                                Outcome::default()
                            }
                            Err(_) => Outcome::refuse(&words::wall_unlock_failed(EN)),
                        }
                    }
                    _ => Outcome::refuse(&words::wall_unlock_failed(EN)),
                };
            }
            if matches!(input, Input::Tap) {
                return Outcome::effect(
                    "locker:unlock",
                    wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                        reason: words::wall_reason(EN),
                        ..wire::ShellOwnerCheck::default()
                    }),
                );
            }
            return Outcome::default();
        }
        if let Some(code) = tag.strip_prefix("type:") {
            self.filter_type = Some(code.to_owned());
            self.loaded = 50;
            return Outcome::default();
        }
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

struct LockerDetailRoom {
    id: String,
    reprompt: bool,
    revealed: BTreeMap<String, Zeroizing<String>>,
    otp_fields: std::collections::BTreeSet<String>,
    plain_values: BTreeMap<String, String>,
    revision_seq: Option<i64>,
}

impl LockerDetailRoom {
    fn new(id: String) -> Self {
        Self {
            id,
            reprompt: false,
            revealed: BTreeMap::new(),
            otp_fields: std::collections::BTreeSet::new(),
            plain_values: BTreeMap::new(),
            revision_seq: None,
        }
    }

    fn perform_reveal(&mut self, e: &mut Event<'_>, id: &str) -> Outcome {
        match e.door.locker_reveal_field(&self.id, id) {
            Ok(value) => {
                self.revealed.insert(id.to_owned(), value);
                Outcome::default()
            }
            Err(_) => Outcome::refuse(&words::wall_unlock_failed(EN)),
        }
    }

    fn perform_copy(&self, e: &mut Event<'_>, id: &str) -> Outcome {
        if let Some(value) = self.plain_values.get(id) {
            if e.door
                .command_result("locker.mark_used", &json!({ "item_id": self.id }))
                .is_err()
            {
                return Outcome::refuse(&words::item_copy_failed(EN));
            }
            return Outcome::effect("locker:copy", clipboard_copy(e.door, value));
        }
        if self.otp_fields.contains(id) {
            if e.door
                .command_result("locker.mark_used", &json!({ "item_id": self.id }))
                .is_err()
            {
                return Outcome::refuse(&words::item_copy_failed(EN));
            }
            return match e.door.locker_otp_code(&self.id, id) {
                Ok(code) => Outcome::effect("locker:copy", clipboard_copy(e.door, &code.code)),
                Err(_) => Outcome::refuse(&words::item_copy_failed(EN)),
            };
        }
        match e.door.locker_reveal_field(&self.id, id) {
            Ok(value) => Outcome::effect("locker:copy", clipboard_copy(e.door, value.as_str())),
            Err(_) => Outcome::refuse(&words::item_copy_failed(EN)),
        }
    }

    /// A sealed value: dots until revealed, then the value with its Hide key. Nothing hides it
    /// on a timer; it goes on Hide, on leaving the item, or when Locker locks (O-8).
    fn secret_fact(&self, sel: &mut Sel, field_id: &str, label: &str) -> wire::RoomFact {
        if let Some(value) = self.revealed.get(field_id) {
            let mut fact = blocks::fact(label, value.as_str(), wire::RoomFactKind::Secret);
            fact.sealed = false;
            let mut fact = blocks::fact_actions(
                sel,
                fact,
                &format!("field/{field_id}"),
                None,
                Some(Handler::Tag(format!("copy:{field_id}"))),
            );
            fact.reveal_selector_id = sel.on(
                format!("field/{field_id}/hide"),
                Handler::Tag(format!("hide:{field_id}")),
            );
            return fact;
        }
        let mut fact = blocks::sealed_fact(
            sel,
            label,
            &format!("field/{field_id}"),
            Handler::Tag(format!("reveal:{field_id}")),
        );
        fact.value = words::item_hidden(EN);
        fact.copy_selector_id = sel.on(
            format!("field/{field_id}/copy"),
            Handler::Tag(format!("copy:{field_id}")),
        );
        fact
    }
}

impl RoomScreen for LockerDetailRoom {
    fn clear_ephemeral(&mut self) {
        self.revealed.clear();
    }

    fn key(&self) -> String {
        format!("locker/item/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let item = match b.run(&reads::ITEM_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(row) => row,
                None => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::title(EN))
                        .secure()
                        .back(&mut b.sel, &words::title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                }
            },
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::title(EN))
                    .secure()
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let revisions = b
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .map(|answer| answer.rows)
            .unwrap_or_default();
        let revision_seq = revisions.first().map(|head| head.seq);
        if self.revision_seq != revision_seq {
            self.revealed.clear();
            self.revision_seq = revision_seq;
        }

        let fields = b
            .run(
                &reads::FIELDS_OF_ITEM,
                &Args::new().text("item_id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();
        self.plain_values = fields
            .iter()
            .filter_map(|field| {
                field
                    .value_text
                    .as_ref()
                    .map(|value| (field.id.clone(), value.clone()))
            })
            .collect();
        self.otp_fields = fields
            .iter()
            .filter(|field| field.kind == "otp")
            .map(|field| field.id.clone())
            .collect();
        let passkeys = b
            .run(
                &reads::PASSKEYS_OF_ITEM,
                &Args::new().text("item_id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default();

        self.reprompt = item.reprompt;
        let type_name = type_label(&item.item_type);
        let mut hero = blocks::hero(&item.title).mark(blocks::initials_mark(
            &initial_of(&item.title),
            "",
            false,
        ));
        if item.starred_at.is_some() {
            hero = hero.starred(&words::tab_starred(EN));
        }
        if item.compromised {
            hero = hero.chip(blocks::chip(
                &words::chip_compromised(EN),
                wire::RoomTone::Warning,
            ));
        }
        if item.reprompt {
            hero = hero.chip(blocks::chip(
                &words::chip_reprompt(EN),
                wire::RoomTone::Neutral,
            ));
        }
        let used_line = item.last_used_at.as_deref().map_or_else(
            || fill(&words::item_never_used_line(EN), &[("type", &type_name)]),
            |at| {
                fill(
                    &words::item_used_line(EN),
                    &[
                        ("type", &type_name),
                        ("day", &super::said::day_in_line(EN, b.door, at)),
                    ],
                )
            },
        );
        hero = hero.line(&used_line);

        let mut blocks_out = vec![hero.block()];

        // The board's two cards: the item's own fields, then what it carries besides.
        let mut code_blocks = Vec::new();
        let mut own_facts = Vec::new();
        let mut recovery_facts = Vec::new();
        let mut notes_facts = Vec::new();
        let mut other_facts = Vec::new();
        let mut file_facts = Vec::new();
        let mut holds_secret = false;
        for f in &fields {
            let own = f.field_key.as_deref().is_some_and(|key| key != "alias");
            let base_label = if f.field_key.as_deref() == Some("url") {
                words::item_address(EN)
            } else {
                f.label.clone()
            };
            let label = match (f.kind.as_str(), f.match_mode.as_deref()) {
                ("url", Some(mode)) if !mode.is_empty() => fill(
                    &words::item_url_match_label(EN),
                    &[("label", &base_label), ("mode", &match_mode_label(mode))],
                ),
                _ => base_label,
            };
            let fact = match f.kind.as_str() {
                "otp" => {
                    holds_secret = true;
                    if let Ok(code) = b.door.locker_otp_code(&self.id, &f.id) {
                        code_blocks.push(code_block(&mut b.sel, &f.id, &code));
                        continue;
                    }
                    blocks::fact(&label, &shared::read_failed(EN), wire::RoomFactKind::Text)
                }
                "sealed" => {
                    holds_secret = true;
                    self.secret_fact(&mut b.sel, &f.id, &label)
                }
                "file" => {
                    // A sealed capture file has no plaintext name or bytes to show.
                    let mut fact =
                        blocks::fact(&words::item_file_hidden(EN), "", wire::RoomFactKind::Secret);
                    fact.sealed = true;
                    file_facts.push(fact);
                    continue;
                }
                "date" => blocks::fact(
                    &label,
                    &stored_date(f.value_text.as_deref().unwrap_or_default()),
                    wire::RoomFactKind::Date,
                ),
                kind => blocks::fact_actions(
                    &mut b.sel,
                    blocks::fact(
                        &label,
                        f.value_text.as_deref().unwrap_or_default(),
                        if kind == "url" {
                            wire::RoomFactKind::Link
                        } else {
                            wire::RoomFactKind::Text
                        },
                    ),
                    &format!("field/{}", f.id),
                    None,
                    Some(Handler::Tag(format!("copy:{}", f.id))),
                ),
            };
            match f.field_key.as_deref() {
                Some("notes") => notes_facts.push(fact),
                Some("recovery_codes") => recovery_facts.push(fact),
                _ if own => own_facts.push(fact),
                _ => other_facts.push(fact),
            }
        }
        blocks_out.extend(code_blocks);
        let key_facts = |facts: Vec<wire::RoomFact>| {
            blocks::text_key_facts(
                facts,
                &words::code_copy(EN),
                &words::fact_show(EN),
                &words::fact_hide(EN),
            )
        };
        if !own_facts.is_empty() {
            blocks_out.push(key_facts(own_facts));
        }
        if holds_secret {
            blocks_out.push(blocks::prose(&words::item_reveal_hint(EN)));
        }

        let passkey_menus: Vec<wire::RoomMenuItem> = passkeys
            .iter()
            .map(|pk| {
                let mut remove = blocks::menu_item(
                    &mut b.sel,
                    &format!("pk/{}/remove", pk.id),
                    &words::item_passkey_remove(EN),
                    Handler::Act(Act::new(
                        "locker.remove_passkey",
                        json!({ "item_id": self.id, "passkey_id": pk.id }),
                    )),
                );
                remove.destructive = true;
                let rename = blocks::menu_item(
                    &mut b.sel,
                    &format!("pk/{}/rename", pk.id),
                    &words::item_passkey_rename(EN),
                    Handler::Open(format!("locker/item/{}/passkey/{}/rename", self.id, pk.id)),
                );
                blocks::submenu(
                    &fill(&words::item_passkey_for(EN), &[("site", &pk.rp_id)]),
                    vec![rename, remove],
                )
            })
            .collect();
        let passkey_facts: Vec<wire::RoomFact> = passkeys
            .iter()
            .map(|pk| {
                let value = match pk.display_name.as_deref().filter(|name| !name.is_empty()) {
                    Some(name) => fill(&words::item_passkey_stored_on(EN), &[("name", name)]),
                    None => words::item_passkey_stored(EN),
                };
                blocks::fact(&words::item_passkey(EN), &value, wire::RoomFactKind::Text)
            })
            .collect();
        let mut tags = b
            .run(&reads::ITEM_TAGS, &Args::new().text("id", &self.id))
            .map(|answer| answer.rows)
            .unwrap_or_default();
        tags.sort_by_key(|tag| tag.title.to_lowercase());
        let mut carried: Vec<wire::RoomFact> = Vec::new();
        if let Some(address) = fields.iter().find(|f| {
            f.field_key.as_deref() == Some("url")
                && f.value_text
                    .as_deref()
                    .is_some_and(|url| website(url).is_some())
        }) {
            carried.push(blocks::fact_actions(
                &mut b.sel,
                blocks::fact(
                    &words::item_change_password(EN),
                    "",
                    wire::RoomFactKind::Link,
                ),
                "website",
                Some(Handler::Tag(format!("website:{}", address.id))),
                None,
            ));
        }
        carried.extend(passkey_facts);
        carried.extend(recovery_facts);
        carried.extend(other_facts);
        if let Some(joined) = tags
            .iter()
            .map(|tag| tag.title.clone())
            .reduce(|first, second| {
                fill(
                    &words::item_tags_joined(EN),
                    &[("first", &first), ("second", &second)],
                )
            })
        {
            carried.push(blocks::fact(
                &words::item_tags(EN),
                &joined,
                wire::RoomFactKind::Text,
            ));
        }
        if !carried.is_empty() {
            blocks_out.push(blocks::inline_text_key_facts(
                carried,
                &words::code_copy(EN),
                &words::fact_show(EN),
                &words::fact_hide(EN),
            ));
        }
        if !notes_facts.is_empty() {
            blocks_out.push(key_facts(notes_facts));
        }

        if !file_facts.is_empty() {
            blocks_out.push(
                blocks::section(&mut b.sel, "section/files", &words::item_files_heading(EN))
                    .block(blocks::facts(file_facts))
                    .into_block(),
            );
        }

        if let Ok(atts) = b.run(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            let rows: Vec<_> = atts
                .rows
                .iter()
                .map(|a| {
                    super::attachments::item(
                        &mut b.sel,
                        a,
                        Handler::Open(super::home::route_for_entity(&a.kind, &a.id)),
                        "locker",
                    )
                })
                .collect();
            if !rows.is_empty() {
                blocks_out.push(blocks::attachments(rows, None));
            }
        }

        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            blocks_out.push(linked_with_add(b, &self.id, connected.linked));
            blocks_out.extend(connected.mentioned);
            blocks_out.extend(connected.unlinked);
            blocks_out.extend(connected.around);
        }

        if let Some(head) = revisions.first().filter(|head| head.count > 0) {
            blocks_out.push(blocks::earlier_versions(
                &mut b.sel,
                u32::try_from(head.count).unwrap_or(u32::MAX),
                Handler::Open(format!("locker/item/{}/versions", self.id)),
            ));
        }

        if let Some(label) = item.arrived_label.as_deref() {
            let line = fill(&shared::origin_line(EN), &[("label", label)]);
            blocks_out.push(blocks::origin(&mut b.sel, &line, None));
        }

        let created = fill(
            &words::item_created(EN),
            &[("date", &dated_with_year(b.door, &item.created_at))],
        );
        let footer = match fields
            .iter()
            .find(|field| field.field_key.as_deref() == Some("password"))
            .and_then(|field| field.value_set_at.as_deref())
        {
            Some(set_at) => fill(
                &words::item_footer_joined(EN),
                &[
                    ("created", &created),
                    (
                        "changed",
                        &fill(
                            &words::item_password_changed(EN),
                            &[("date", &dated_with_year(b.door, set_at))],
                        ),
                    ),
                ],
            ),
            None => created,
        };
        blocks_out.push(blocks::prose(&footer));

        let starred = item.starred_at.is_some();
        let star_act = if starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        };
        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back()),
        );
        trash_item.destructive = true;
        let menu = blocks::menu(
            "header/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/field_add",
                        &words::item_field_add(EN),
                        Handler::Open(format!("locker/item/{}/field/new", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/fields",
                        &words::item_field_manage(EN),
                        Handler::Open(format!("locker/item/{}/fields", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/type",
                        &words::item_change_type(EN),
                        Handler::Open(format!("locker/item/{}/type", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/star",
                        &if starred {
                            words::item_menu_unstar(EN)
                        } else {
                            words::item_menu_star(EN)
                        },
                        Handler::Act(star_act),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/lock",
                        &words::lock_action(EN),
                        Handler::Tag("locker:lock".to_owned()),
                    ),
                ]
                .into_iter()
                .chain(passkey_menus)
                .chain([trash_item])
                .collect(),
            )],
            &mut b.sel,
        );

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&item.title)
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::item_menu_edit(EN),
                Handler::Open(format!("locker/item/{}/edit", self.id)),
            )
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if let Some((kind, id)) = tag
            .strip_prefix("open:")
            .and_then(|value| value.split_once(':'))
        {
            let route = match kind {
                "person" => format!("person/{id}"),
                "event" => format!("calendar/event/{id}"),
                "task" => format!("reminders/task/{id}"),
                "workout" => format!("health/workout/{id}"),
                "note" => format!("notes/note/{id}"),
                "document" => format!("docs/doc/{id}"),
                "photo" => format!("photos/photo/{id}"),
                "account" => format!("money/account/{id}"),
                "txn" => format!("money/txn/{id}"),
                "locker_item" => format!("locker/item/{id}"),
                _ => return Outcome::default(),
            };
            return Outcome::push(&route);
        }
        if tag == "locker:lock" {
            return lock_outcome(e);
        }
        if tag == "locker:copy" {
            return match input {
                Input::Effect(result) => match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Done(_)) => {
                        Outcome::say(&words::item_copied(EN))
                    }
                    _ => Outcome::refuse(&words::item_copy_failed(EN)),
                },
                _ => Outcome::default(),
            };
        }
        if let Some(id) = tag.strip_prefix("website:") {
            return match self.plain_values.get(id).and_then(|url| website(url)) {
                Some(url) => Outcome::effect(
                    "locker:website",
                    wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl { url }),
                ),
                None => Outcome::refuse(&words::item_website_failed(EN)),
            };
        }
        if tag == "locker:website" {
            return match input {
                Input::Effect(result) => match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Done(_)) => Outcome::default(),
                    _ => Outcome::refuse(&words::item_website_failed(EN)),
                },
                _ => Outcome::default(),
            };
        }
        if tag == "code:refresh" {
            return Outcome::default();
        }
        if let Some(rest) = tag.strip_prefix("reprompt:") {
            return match input {
                Input::Effect(result) => match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.passed => {
                        if let Some(id) = rest.strip_prefix("reveal:") {
                            self.perform_reveal(e, id)
                        } else if let Some(id) = rest.strip_prefix("copy:") {
                            self.perform_copy(e, id)
                        } else {
                            Outcome::default()
                        }
                    }
                    _ => Outcome::refuse(&words::wall_unlock_failed(EN)),
                },
                _ => Outcome::default(),
            };
        }
        if let Some(id) = tag.strip_prefix("reveal:") {
            if self.reprompt {
                return Outcome::effect(
                    &format!("reprompt:{tag}"),
                    wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                        reason: words::reprompt_reason(EN),
                        ..wire::ShellOwnerCheck::default()
                    }),
                );
            }
            return self.perform_reveal(e, id);
        }
        if let Some(id) = tag.strip_prefix("hide:") {
            self.revealed.remove(id);
            return Outcome::default();
        }
        if let Some(id) = tag.strip_prefix("copy:") {
            if self.reprompt {
                return Outcome::effect(
                    &format!("reprompt:{tag}"),
                    wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                        reason: words::reprompt_reason(EN),
                        ..wire::ShellOwnerCheck::default()
                    }),
                );
            }
            return self.perform_copy(e, id);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct OwnFields {
    before: Vec<BuiltIn>,
    codes: Vec<BuiltIn>,
    after: Vec<BuiltIn>,
}

/// One form with every field the item's type keeps (O-9). Secrets never come to it: a secret
/// field starts empty and only what the member types replaces the saved value.
struct LockerItemForm {
    id: Option<String>,
    item_type: String,
    loaded: bool,
    dirty: bool,
    expected_rev: Option<i64>,
    compromised: bool,
    was_compromised: bool,
    reprompt: bool,
    was_reprompt: bool,
    /// Each plain field's value when the form opened, by its key.
    plain: BTreeMap<String, String>,
    /// The secrets that hold a saved value, by key.
    stored: std::collections::BTreeSet<String>,
    reminders: BTreeMap<String, Vec<String>>,
    remind: BTreeMap<String, bool>,
    /// The item's first address: its row id and value.
    address: Option<(String, String)>,
    url_match_mode: Option<String>,
    was_url_match_mode: Option<String>,
    tags: Vec<String>,
    /// The generator's length and symbol choice, and the password it last drew: held only in this
    /// room, so a relock or leaving drops it with the rest of the editor.
    gen_length: u32,
    gen_symbols: bool,
    generated: Option<Zeroizing<String>>,
}

struct PasskeyRenameForm {
    item_id: String,
    passkey_id: String,
    dirty: bool,
}

impl PasskeyRenameForm {
    fn new(item_id: String, passkey_id: String) -> Self {
        Self {
            item_id,
            passkey_id,
            dirty: false,
        }
    }
}

impl RoomScreen for PasskeyRenameForm {
    fn key(&self) -> String {
        format!(
            "locker/item/{}/passkey/{}/rename",
            self.item_id, self.passkey_id
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let passkey = b
            .run(
                &reads::PASSKEYS_OF_ITEM,
                &Args::new().text("item_id", &self.item_id),
            )
            .ok()
            .and_then(|answer| {
                answer
                    .rows
                    .into_iter()
                    .find(|row| row.id == self.passkey_id)
            });
        let Some(passkey) = passkey else {
            return room(wire::RoomKind::Editor, &self.key())
                .title(&words::item_passkey_rename(EN))
                .secure()
                .back(&mut b.sel, &words::title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "display_name",
            &words::item_passkey_name(EN),
            wire::RoomTextKind::Line,
            passkey.display_name.as_deref().unwrap_or_default(),
            MAX_TEXT,
        )
        .build();
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("passkey:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        );
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::item_passkey_rename(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![form::form(
                vec![field],
                Vec::new(),
                Save::Explicit(save),
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
            return Outcome::default();
        }
        if tag != "passkey:save" {
            return Outcome::default();
        }
        let display_name =
            e.ui.fields
                .value("display_name")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let passkey = match e.door.reader().and_then(|reader| {
            reader
                .run(
                    &reads::PASSKEYS_OF_ITEM,
                    &Args::new().text("item_id", &self.item_id),
                )
                .map_err(super::door::Refused::unread)
        }) {
            Ok(answer) => answer
                .rows
                .into_iter()
                .find(|row| row.id == self.passkey_id),
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        let Some(passkey) = passkey else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        match e.door.act(&Act::new(
            "locker.set_passkey",
            json!({
                "item_id": self.item_id,
                "passkey_id": self.passkey_id,
                "rp_id": passkey.rp_id,
                "display_name": display_name,
            }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl LockerItemForm {
    fn new_item() -> Self {
        Self::of(None)
    }

    fn edit_item(id: String) -> Self {
        Self::of(Some(id))
    }

    fn of(id: Option<String>) -> Self {
        Self {
            loaded: id.is_none(),
            id,
            item_type: "login".to_owned(),
            dirty: false,
            expected_rev: None,
            compromised: false,
            was_compromised: false,
            reprompt: false,
            was_reprompt: false,
            plain: BTreeMap::new(),
            stored: std::collections::BTreeSet::new(),
            reminders: BTreeMap::new(),
            remind: BTreeMap::new(),
            address: None,
            url_match_mode: None,
            was_url_match_mode: None,
            tags: Vec::new(),
            gen_length: crate::kit::password::DEFAULT_LENGTH,
            gen_symbols: true,
            generated: None,
        }
    }

    /// Draw a password and put it in the password field.
    fn draw(&mut self, e: &mut Event<'_>) {
        let value = crate::kit::password::generate_secure(self.gen_length, self.gen_symbols);
        e.ui.fields.get_or("password", "");
        if let Some(field) = e.ui.fields.get_mut("password") {
            field.set(value.as_str());
        }
        self.generated = Some(value);
        self.dirty = true;
    }

    /// A changed length or symbol choice redraws a password already drawn, so what is shown is
    /// what the field holds.
    fn redraw(&mut self, e: &mut Event<'_>) {
        if self.generated.is_some() {
            self.draw(e);
        }
    }

    fn generator_blocks(&mut self, b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
        let mut out = vec![
            blocks::row(
                &mut b.sel,
                "gen/make",
                &if self.generated.is_some() {
                    words::gen_again(EN)
                } else {
                    words::gen_make(EN)
                },
                Handler::Tag("gen:make".to_owned()),
            )
            .meta(&words::gen_meta(EN))
            .mark(blocks::glyph_mark("Key", "app.locker"))
            .into_block(),
        ];
        if let Some(value) = &self.generated {
            let mut fact = blocks::fact(
                &words::gen_value(EN),
                value.as_str(),
                wire::RoomFactKind::Secret,
            );
            fact.sealed = false;
            out.push(blocks::facts(vec![fact]));
        }
        let lengths = crate::kit::password::LENGTHS
            .iter()
            .map(|length| {
                blocks::option(
                    &length.to_string(),
                    &length.to_string(),
                    *length == self.gen_length,
                )
            })
            .collect();
        out.push(blocks::choice_block(blocks::choice(
            &mut b.sel,
            "gen/length",
            &words::gen_length(EN),
            wire::RoomChoiceStyle::Segmented,
            false,
            lengths,
            "gen:length",
        )));
        out.push(blocks::choice_block(blocks::choice(
            &mut b.sel,
            "gen/symbols",
            &words::gen_symbols(EN),
            wire::RoomChoiceStyle::Segmented,
            false,
            vec![
                blocks::option("on", &words::gen_symbols_on(EN), self.gen_symbols),
                blocks::option("off", &words::gen_symbols_off(EN), !self.gen_symbols),
            ],
            "gen:symbols",
        )));
        out
    }

    fn load(&mut self, b: &mut Build<'_>, id: &str) {
        let item = b
            .run(&reads::ITEM_BY_ID, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next());
        let head = b
            .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.first().map(|row| row.seq));
        let fields = b.run(&reads::FIELDS_OF_ITEM, &Args::new().text("item_id", id));
        let tags = b.run(&reads::ITEM_TAGS, &Args::new().text("id", id));
        let (Some(item), Some(head), Ok(fields), Ok(tags)) = (item, head, fields, tags) else {
            return;
        };
        self.item_type = item.item_type;
        self.compromised = item.compromised;
        self.was_compromised = item.compromised;
        self.reprompt = item.reprompt;
        self.was_reprompt = item.reprompt;
        self.expected_rev = Some(head);
        b.ui.fields.reset("title", &item.title);
        for field in fields.rows {
            let Some(key) = field.field_key else {
                continue;
            };
            if key == "url" {
                if self.address.is_none() {
                    let value = field.value_text.unwrap_or_default();
                    b.ui.fields.reset("url", &value);
                    self.address = Some((field.id, value));
                    self.url_match_mode.clone_from(&field.match_mode);
                    self.was_url_match_mode = field.match_mode;
                }
            } else if centraid_vault::commands::locker::is_sealed_kind(&field.kind) {
                self.stored.insert(key);
            } else if let Some(value) = field.value_text {
                let value = if is_month_key(&self.item_type, &key) {
                    expiry_display(&value).unwrap_or(value)
                } else {
                    value
                };
                b.ui.fields.reset(&key, &value);
                self.plain.insert(key, value);
            }
        }
        self.reminders = field_reminders(b, id);
        for key in self.plain.keys() {
            if self.reminders.contains_key(&field_id_of(id, key)) {
                self.remind.insert(key.clone(), true);
            }
        }
        self.tags = tags.rows.into_iter().map(|tag| tag.title).collect();
        self.tags.sort_by_key(|tag| tag.to_lowercase());
        b.ui.fields.reset("tags", self.tags.join(", "));
        self.loaded = true;
    }

    /// The type's own fields in the board's order: the values before any one-time code, the
    /// address, the one-time codes, the notes, then the values the type lists after its codes.
    fn own_fields(&self) -> OwnFields {
        let mut own = centraid_vault::commands::locker::schema::built_ins(&self.item_type)
            .into_iter()
            .filter(|field| field.single && field.key != "notes" && field.kind != "file")
            .peekable();
        let mut fields = OwnFields::default();
        while let Some(field) = own.next_if(|field| field.kind != "otp") {
            fields.before.push(field);
        }
        while let Some(field) = own.next_if(|field| field.kind == "otp") {
            fields.codes.push(field);
        }
        fields.after.extend(own);
        fields
    }

    /// What the save sends: the fields to write and the field ids to remove.
    fn changes(
        &self,
        e: &mut Event<'_>,
        item_id: &str,
    ) -> Result<(Vec<Value>, Vec<String>), String> {
        let own = self.own_fields();
        let notes = centraid_vault::commands::locker::schema::built_in(&self.item_type, "notes");
        let mut writes = Vec::new();
        let mut removes = Vec::new();
        for field in own
            .before
            .iter()
            .chain(&own.codes)
            .chain(&own.after)
            .chain(notes.iter())
        {
            let typed = e.ui.fields.value(field.key).unwrap_or_default();
            if centraid_vault::commands::locker::is_sealed_kind(field.kind) {
                if typed.is_empty() {
                    continue;
                }
                let value = Zeroizing::new(if field.kind == "otp" {
                    centraid_core::locker_totp::seed_of(typed)
                        .map_err(|refusal| refusal.sentence().to_owned())?
                } else {
                    typed.to_owned()
                });
                let field_id = centraid_vault::commands::locker::field_id_of(item_id, field.key);
                let (sealed, key_id) = e
                    .door
                    .locker_seal_field(&field_id, &value)
                    .map_err(|_| shared::write_refused(EN))?;
                writes.push(json!({
                    "field_id": field_id,
                    "field_key": field.key,
                    "value": sealed,
                    "key_id": key_id,
                    "changed": true,
                }));
                continue;
            }
            let value = typed.trim();
            let before = self.plain.get(field.key).map_or("", String::as_str);
            if value == before {
                continue;
            }
            if value.len() > centraid_vault::commands::locker::PLAIN_VALUE_BUDGET_BYTES {
                return Err(shared::write_refused(EN));
            }
            if value.is_empty() {
                removes.push(centraid_vault::commands::locker::field_id_of(
                    item_id, field.key,
                ));
            } else {
                writes.push(json!({ "field_key": field.key, "value": value }));
            }
        }
        let address =
            e.ui.fields
                .value("url")
                .unwrap_or_default()
                .trim()
                .to_owned();
        match &self.address {
            Some((id, before))
                if *before != address || self.url_match_mode != self.was_url_match_mode =>
            {
                if address.is_empty() {
                    removes.push(id.clone());
                } else {
                    writes.push(json!({
                        "field_id": id,
                        "field_key": "url",
                        "value": address,
                        "match_mode": self.url_match_mode,
                    }));
                }
            }
            None if !address.is_empty() => {
                let mut entry = json!({
                    "field_id": mint_uuid_v7(e.door.now_ms()),
                    "field_key": "url",
                    "value": address,
                });
                if let Some(mode) = &self.url_match_mode {
                    entry["match_mode"] = json!(mode);
                }
                writes.push(entry);
            }
            _ => {}
        }
        Ok((writes, removes))
    }

    /// The tags the member typed: comma-separated, trimmed, each once.
    fn typed_tags(e: &Event<'_>) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for tag in e.ui.fields.value("tags").unwrap_or_default().split(',') {
            let tag = tag.trim();
            if !tag.is_empty() && !tags.iter().any(|seen| seen.eq_ignore_ascii_case(tag)) {
                tags.push(tag.to_owned());
            }
        }
        tags
    }
}

impl RoomScreen for LockerItemForm {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("locker/item/{id}/edit"),
            None => NEW_ITEM.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded
            && let Some(id) = self.id.clone()
        {
            self.load(b, &id);
        }

        let mut blocks_out = vec![blocks::prose(&words::editor_note(EN))];
        if self.id.is_none() {
            let type_options: Vec<wire::RoomOption> = ITEM_TYPES
                .iter()
                .map(|code| blocks::option(code, &type_label(code), *code == self.item_type))
                .collect();
            blocks_out.push(blocks::choice_block(blocks::choice(
                &mut b.sel,
                "choice/type",
                &words::item_type_label(EN),
                wire::RoomChoiceStyle::Menu,
                false,
                type_options,
                "item:type",
            )));
        }

        let mut entries = vec![
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "title",
                &words::item_title_label(EN),
                wire::RoomTextKind::Line,
                "",
                MAX_TEXT,
            )
            .build(),
        ];
        let own = self.own_fields();
        let entry = |b: &mut Build<'_>, field: &BuiltIn, label: &str, kind| {
            if centraid_vault::commands::locker::is_sealed_kind(field.kind) {
                let secret = form::secret_entry(
                    &mut b.sel,
                    &mut b.ui.fields,
                    field.key,
                    &format!("field/{}", field.key),
                    label,
                );
                let hint = match (field.kind, self.stored.contains(field.key)) {
                    (_, true) => words::editor_secret_stored(EN),
                    ("otp", false) => words::editor_code_hint(EN),
                    _ => String::new(),
                };
                return if hint.is_empty() {
                    secret.build()
                } else {
                    secret.hint(&hint).build()
                };
            }
            let month = is_month_key(&self.item_type, field.key);
            if field.kind == "date" && !month {
                let value = b.ui.fields.get_or(field.key, "").value().to_owned();
                return date_entry(b, field.key, label, &value);
            }
            let text = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                field.key,
                label,
                kind,
                "",
                centraid_vault::commands::locker::PLAIN_VALUE_BUDGET_BYTES,
            );
            if month {
                text.hint(&words::month_year_hint(EN)).build()
            } else {
                text.build()
            }
        };
        let remind_after = |b: &mut Build<'_>, field: &BuiltIn| {
            (field.kind == "date"
                && reminds(Some(field.key))
                && b.ui
                    .fields
                    .value(field.key)
                    .is_some_and(|value| !value.trim().is_empty()))
            .then(|| {
                remind_toggle(
                    b,
                    &format!("remind:{}", field.key),
                    self.remind.get(field.key).copied().unwrap_or(false),
                )
            })
        };
        for field in &own.before {
            entries.push(entry(b, field, field.label, wire::RoomTextKind::Line));
            entries.extend(remind_after(b, field));
        }
        if let Some(url) =
            centraid_vault::commands::locker::schema::built_in(&self.item_type, "url")
        {
            entries.push(entry(
                b,
                &url,
                &words::item_address(EN),
                wire::RoomTextKind::Url,
            ));
        }
        for field in &own.codes {
            entries.push(entry(b, field, field.label, wire::RoomTextKind::Line));
        }
        if let Some(notes) =
            centraid_vault::commands::locker::schema::built_in(&self.item_type, "notes")
        {
            entries.push(entry(
                b,
                &notes,
                &words::editor_notes(EN),
                wire::RoomTextKind::Paragraph,
            ));
        }
        for field in &own.after {
            entries.push(entry(b, field, field.label, wire::RoomTextKind::Line));
            entries.extend(remind_after(b, field));
        }
        if centraid_vault::commands::locker::schema::built_in(&self.item_type, "url").is_some() {
            entries.push(
                form::choice(
                    &mut b.sel,
                    "url_match_mode",
                    &words::item_field_match_mode(EN),
                    wire::RoomChoiceStyle::Menu,
                    match_mode_options(self.url_match_mode.as_deref()),
                )
                .build(),
            );
        }
        entries.push(
            form::toggle(
                &mut b.sel,
                "reprompt",
                &words::editor_reprompt(EN),
                self.reprompt,
            )
            .build(),
        );
        entries.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "tags",
                &words::item_tags(EN),
                wire::RoomTextKind::Line,
                "",
                MAX_TEXT,
            )
            .hint(&words::editor_tags_hint(EN))
            .build(),
        );
        entries.push(
            form::toggle(
                &mut b.sel,
                "compromised",
                &words::editor_compromised(EN),
                self.compromised,
            )
            .build(),
        );

        // Locker forms keep edits in memory until an explicit save.
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("item:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        );
        blocks_out.push(form::form(entries, Vec::new(), Save::Explicit(save)));
        if centraid_vault::commands::locker::schema::built_in(&self.item_type, "password").is_some()
        {
            blocks_out.extend(self.generator_blocks(b));
        }

        let title = if self.id.is_some() {
            words::item_edit(EN)
        } else {
            words::item_add(EN)
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .secure()
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "item:type" {
            if let Input::Option(code) = input {
                self.item_type = code.clone();
                self.dirty = true;
            }
            return Outcome::default();
        }
        if tag == "url_match_mode" {
            if let Input::Option(mode) = input {
                self.url_match_mode = (!mode.is_empty()).then(|| mode.clone());
                self.dirty = true;
            }
            return Outcome::default();
        }
        if let Input::Moment(day) = input {
            e.ui.fields.reset(tag, day.clone());
            self.dirty = true;
            return Outcome::default();
        }
        if let Input::Flag(on) = input {
            if let Some(key) = tag.strip_prefix("remind:") {
                self.remind.insert(key.to_owned(), *on);
                self.dirty = true;
            } else if tag == "compromised" {
                self.compromised = *on;
                self.dirty = true;
            } else if tag == "reprompt" {
                self.reprompt = *on;
                self.dirty = true;
            }
            return Outcome::default();
        }
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
            return Outcome::default();
        }
        match (tag, input) {
            ("gen:length", Input::Option(choice)) => {
                if let Ok(length) = choice.parse::<u32>()
                    && crate::kit::password::LENGTHS.contains(&length)
                {
                    self.gen_length = length;
                    self.redraw(e);
                }
                return Outcome::default();
            }
            ("gen:symbols", Input::Option(choice)) => {
                self.gen_symbols = choice == "on";
                self.redraw(e);
                return Outcome::default();
            }
            ("gen:make", _) => {
                self.draw(e);
                return Outcome::default();
            }
            _ => {}
        }
        if tag != "item:save" {
            return Outcome::default();
        }
        let title =
            e.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if title.is_empty() {
            return Outcome::refuse(&words::item_title_required(EN));
        }
        let item_id = self
            .id
            .clone()
            .unwrap_or_else(|| mint_uuid_v7(e.door.now_ms()));
        let (writes, removes) = match self.changes(e, &item_id) {
            Ok(changes) => changes,
            Err(sentence) => return Outcome::refuse(&sentence),
        };
        let act = if self.id.is_some() {
            let mut obj = Map::new();
            obj.insert("item_id".to_owned(), Value::String(item_id.clone()));
            obj.insert("title".to_owned(), Value::String(title));
            if self.compromised != self.was_compromised {
                obj.insert("compromised".to_owned(), Value::Bool(self.compromised));
            }
            if self.reprompt != self.was_reprompt {
                obj.insert("reprompt".to_owned(), Value::Bool(self.reprompt));
            }
            if !writes.is_empty() {
                obj.insert("fields".to_owned(), Value::Array(writes));
            }
            if !removes.is_empty() {
                obj.insert("remove".to_owned(), json!(removes));
            }
            if let Some(rev) = self.expected_rev {
                obj.insert("expected_rev".to_owned(), json!(rev));
            }
            Act::new("locker.edit_item", Value::Object(obj))
        } else {
            Act::new(
                "locker.add_item",
                json!({
                    "item_id": item_id,
                    "type": self.item_type,
                    "title": title,
                    "compromised": self.compromised,
                    "reprompt": self.reprompt,
                    "fields": writes,
                }),
            )
        };
        let done = match e.door.act(&act) {
            Ok(done) => done,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        for field in own_dates(&self.own_fields()) {
            let typed = e.ui.fields.value(field.key).unwrap_or_default().trim();
            if typed.is_empty() {
                continue;
            }
            let wanted = self.remind.get(field.key).copied().unwrap_or(false);
            let field_id = field_id_of(&item_id, field.key);
            let held = self.reminders.get(&field_id).cloned().unwrap_or_default();
            if let Err(sentence) = set_field_reminder(e, &item_id, &field_id, &held, wanted) {
                return Outcome::refuse(&sentence);
            }
        }
        let typed = Self::typed_tags(e);
        let added = typed
            .iter()
            .filter(|tag| !self.tags.iter().any(|had| had.eq_ignore_ascii_case(tag)))
            .map(|tag| ("tag.add", tag));
        let removed = self
            .tags
            .iter()
            .filter(|had| !typed.iter().any(|tag| tag.eq_ignore_ascii_case(had)))
            .map(|tag| ("tag.remove", tag));
        for (verb, label) in added.chain(removed) {
            if let Err(refused) = e
                .door
                .act(&Act::new(verb, json!({ "ids": [item_id], "label": label })))
            {
                return Outcome::refuse(&refused.0);
            }
        }
        committed_pop(done, &words::item_saved(EN))
    }
}

struct ChangeTypeRoom {
    id: String,
    current_type: String,
    loaded: bool,
}

impl ChangeTypeRoom {
    fn new(id: String) -> Self {
        Self {
            id,
            current_type: "login".to_owned(),
            loaded: false,
        }
    }
}

impl RoomScreen for ChangeTypeRoom {
    fn key(&self) -> String {
        format!("locker/item/{}/type", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(ans) = b.run(&reads::ITEM_BY_ID, &Args::new().text("id", &self.id))
                && let Some(item) = ans.rows.into_iter().next()
            {
                self.current_type = item.item_type;
            }
            self.loaded = true;
        }
        let rows: Vec<wire::RoomBlock> = ITEM_TYPES
            .iter()
            .map(|code| {
                blocks::row(
                    &mut b.sel,
                    &format!("type/{code}"),
                    &type_label(code),
                    Handler::Tag(format!("set_type:{code}")),
                )
                .selected(*code == self.current_type)
                .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::item_change_type(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "section/types", &words::item_type_label(EN))
                    .blocks(rows)
                    .into_block(),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(new_type) = tag.strip_prefix("set_type:") else {
            return Outcome::default();
        };
        match e.door.act(&Act::new(
            "locker.edit_item",
            json!({ "item_id": self.id, "type": new_type }),
        )) {
            Ok(done) => committed_pop(done, &words::item_type_changed(EN)),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct LockerFieldsRoom {
    item_id: String,
}

impl LockerFieldsRoom {
    fn new(item_id: String) -> Self {
        Self { item_id }
    }
}

impl RoomScreen for LockerFieldsRoom {
    fn key(&self) -> String {
        format!("locker/item/{}/fields", self.item_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let fields = match b.run(
            &reads::FIELDS_OF_ITEM,
            &Args::new().text("item_id", &self.item_id),
        ) {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::item_fields_heading(EN))
                    .secure()
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let rows: Vec<wire::RoomBlock> = fields
            .iter()
            .map(|field| {
                let label = if field.kind == "sealed" || field.kind == "otp" {
                    format!("{} · ••••••", field.label)
                } else {
                    field.label.clone()
                };
                let edit = blocks::menu_item(
                    &mut b.sel,
                    &format!("field/{}/edit", field.id),
                    &words::item_field_edit(EN),
                    Handler::Open(format!(
                        "locker/item/{}/field/{}/edit",
                        self.item_id, field.id
                    )),
                );
                let mut remove = blocks::menu_item(
                    &mut b.sel,
                    &format!("field/{}/remove", field.id),
                    &words::item_field_remove(EN),
                    Handler::Act(Act::new(
                        "locker.remove_field",
                        json!({ "item_id": self.item_id, "field_id": field.id }),
                    )),
                );
                remove.destructive = true;
                let menu = blocks::menu(
                    &format!("field/{}/menu", field.id),
                    vec![blocks::menu_section("", vec![edit, remove])],
                    &mut b.sel,
                );
                blocks::still_row(&mut b.sel, &format!("field/{}", field.id), &label)
                    .meta(&field_kind_label(&field.kind))
                    .menu(menu)
                    .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::item_fields_heading(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::section(
                    &mut b.sel,
                    "section/fields",
                    &words::item_fields_heading(EN),
                )
                .blocks(rows)
                .into_block(),
            ])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

struct AddFieldForm {
    item_id: String,
    field_id: Option<String>,
    kind: String,
    original_kind: Option<String>,
    label: String,
    value: String,
    match_mode: Option<String>,
    field_key: Option<String>,
    month: bool,
    reminders: Vec<String>,
    remind: bool,
    loaded: bool,
    dirty: bool,
}

impl AddFieldForm {
    fn new(item_id: String) -> Self {
        Self {
            item_id,
            field_id: None,
            kind: "text".to_owned(),
            original_kind: None,
            label: String::new(),
            value: String::new(),
            match_mode: None,
            field_key: None,
            month: false,
            reminders: Vec::new(),
            remind: false,
            loaded: true,
            dirty: false,
        }
    }

    fn edit(item_id: String, field_id: String) -> Self {
        Self {
            item_id,
            field_id: Some(field_id),
            kind: "text".to_owned(),
            original_kind: None,
            label: String::new(),
            value: String::new(),
            match_mode: None,
            field_key: None,
            month: false,
            reminders: Vec::new(),
            remind: false,
            loaded: false,
            dirty: false,
        }
    }
}

impl RoomScreen for AddFieldForm {
    fn key(&self) -> String {
        match &self.field_id {
            Some(field_id) => format!("locker/item/{}/field/{field_id}/edit", self.item_id),
            None => format!("locker/item/{}/field/new", self.item_id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(answer) = b.run(
                &reads::FIELDS_OF_ITEM,
                &Args::new().text("item_id", &self.item_id),
            ) && let Some(field) = answer
                .rows
                .into_iter()
                .find(|field| Some(field.id.as_str()) == self.field_id.as_deref())
            {
                self.kind = field.kind;
                self.original_kind = Some(self.kind.clone());
                self.label = field.label;
                self.match_mode = field.match_mode;
                if !matches!(self.kind.as_str(), "sealed" | "otp") {
                    self.value = field.value_text.unwrap_or_default();
                }
                self.month = field.field_key.as_deref().is_some_and(|key| {
                    b.run(&reads::ITEM_BY_ID, &Args::new().text("id", &self.item_id))
                        .ok()
                        .and_then(|answer| answer.rows.into_iter().next())
                        .is_some_and(|item| is_month_key(&item.item_type, key))
                });
                if self.month {
                    self.value = expiry_display(&self.value).unwrap_or_else(|| self.value.clone());
                }
                self.field_key = field.field_key;
                self.reminders = field_reminders(b, &self.item_id)
                    .remove(&field.id)
                    .unwrap_or_default();
                self.remind = !self.reminders.is_empty();
            }
            self.loaded = true;
        }
        let [text, sealed, url, date, otp, _file] = FIELD_KINDS;
        let kind_options: Vec<wire::RoomOption> = [text, url, date, sealed, otp]
            .into_iter()
            .map(|kind| blocks::option(kind, &field_kind_label(kind), kind == self.kind))
            .collect();
        let kind_choice = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "choice/kind",
            &words::item_field_kind(EN),
            wire::RoomChoiceStyle::Menu,
            false,
            kind_options,
            "field:kind",
        ));
        let label = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "label",
            &words::item_field_label(EN),
            wire::RoomTextKind::Line,
            &self.label,
            MAX_TEXT,
        )
        .build();
        let value_label =
            if self.field_id.is_some() && matches!(self.kind.as_str(), "sealed" | "otp") {
                words::item_field_secret_replacement(EN)
            } else {
                words::item_field_value(EN)
            };
        let value_selector = format!("field/value/{}", self.kind);
        let dated = self.kind == "date" && !self.month;
        let value = if matches!(self.kind.as_str(), "sealed" | "otp") {
            form::secret_entry(
                &mut b.sel,
                &mut b.ui.fields,
                "value",
                &value_selector,
                &value_label,
            )
        } else {
            form::text_with_selector(
                &mut b.sel,
                &mut b.ui.fields,
                form::TextEntry {
                    name: "value",
                    selector: &value_selector,
                    label: &value_label,
                    kind: wire::RoomTextKind::Line,
                    initial: &self.value,
                    max_chars: centraid_vault::commands::locker::PLAIN_VALUE_BUDGET_BYTES,
                },
            )
        };
        let value = if self.month {
            value.hint(&words::month_year_hint(EN))
        } else {
            value
        }
        .build();
        let shown = b.ui.fields.get_or("value", &self.value).value().to_owned();
        let value = if dated {
            date_entry(b, "value", &value_label, &shown)
        } else {
            value
        };
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("field:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        );
        let mut form_fields = vec![label, value];
        if self.kind == "date" && reminds(self.field_key.as_deref()) && !shown.trim().is_empty() {
            form_fields.push(remind_toggle(b, "remind", self.remind));
        }
        if self.kind == "url" {
            form_fields.push(
                form::choice(
                    &mut b.sel,
                    "match_mode",
                    &words::item_field_match_mode(EN),
                    wire::RoomChoiceStyle::Menu,
                    match_mode_options(self.match_mode.as_deref()),
                )
                .build(),
            );
        }
        let form_block = form::form(form_fields, Vec::new(), Save::Explicit(save));
        let title = if self.field_id.is_some() {
            words::item_field_edit(EN)
        } else {
            words::item_field_add(EN)
        };
        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .secure()
            .ready(vec![kind_choice, form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "field:kind" {
            if let Input::Option(kind) = input {
                if kind != &self.kind {
                    e.ui.fields.reset("value", "");
                    if kind != "url" {
                        self.match_mode = None;
                    }
                }
                self.kind = kind.clone();
                self.dirty = true;
            }
            return Outcome::default();
        }
        if tag == "match_mode" {
            if let Input::Option(mode) = input {
                self.match_mode = (!mode.is_empty()).then(|| mode.clone());
                self.dirty = true;
            }
            return Outcome::default();
        }
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
            return Outcome::default();
        }
        if let Input::Moment(day) = input {
            e.ui.fields.reset("value", day.clone());
            self.dirty = true;
            return Outcome::default();
        }
        if let ("remind", Input::Flag(on)) = (tag, input) {
            self.remind = *on;
            self.dirty = true;
            return Outcome::default();
        }
        if tag != "field:save" {
            return Outcome::default();
        }
        let label =
            e.ui.fields
                .value("label")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let raw_value = e.ui.fields.value("value").unwrap_or_default();
        let value = Zeroizing::new(if self.kind == "otp" && !raw_value.is_empty() {
            match centraid_core::locker_totp::seed_of(raw_value) {
                Ok(seed) => seed,
                Err(refusal) => return Outcome::refuse(refusal.sentence()),
            }
        } else if self.kind == "sealed" {
            raw_value.to_owned()
        } else {
            raw_value.trim().to_owned()
        });
        if label.is_empty() {
            return Outcome::refuse(&shared::write_refused(EN));
        }
        if !matches!(self.kind.as_str(), "sealed" | "otp")
            && value.len() > centraid_vault::commands::locker::PLAIN_VALUE_BUDGET_BYTES
        {
            return Outcome::refuse(&shared::write_refused(EN));
        }
        let field_id = self
            .field_id
            .clone()
            .unwrap_or_else(|| mint_uuid_v7(e.door.now_ms()));
        let mut input = json!({
            "item_id": self.item_id,
            "field_id": field_id,
            "label": label,
            "kind": self.kind,
        });
        if value.is_empty() && matches!(self.kind.as_str(), "sealed" | "otp") {
            if self.field_id.is_none()
                || self
                    .original_kind
                    .as_deref()
                    .is_none_or(|kind| kind != self.kind.as_str())
            {
                return Outcome::refuse(&shared::write_refused(EN));
            }
        } else if matches!(self.kind.as_str(), "sealed" | "otp") {
            let (sealed, key_id) = match e.door.locker_seal_field(&field_id, &value) {
                Ok(sealed) => sealed,
                Err(_) => return Outcome::refuse(&shared::write_refused(EN)),
            };
            input["value"] = Value::String(sealed);
            input["key_id"] = Value::String(key_id);
            input["changed"] = Value::Bool(true);
        } else {
            input["value"] = Value::String(value.to_string());
        }
        if self.kind == "url" {
            input["match_mode"] = self
                .match_mode
                .as_deref()
                .map_or(Value::Null, |mode| Value::String(mode.to_owned()));
        }
        let done = match e.door.act(&Act::new("locker.set_field", input)) {
            Ok(done) => done,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        if self.kind == "date" && reminds(self.field_key.as_deref()) {
            let wanted = self.remind && !value.is_empty();
            if let Err(sentence) =
                set_field_reminder(e, &self.item_id, &field_id, &self.reminders, wanted)
            {
                return Outcome::refuse(&sentence);
            }
        }
        committed_pop(done, &words::item_field_saved(EN))
    }
}

/// The alert with its expiry day (a month runs out on its last day), once the day its reminder
/// fires, at 09:00 less the lead, has come.
fn due_expiry(
    mut alert: reads::LockerExpiryAlert,
    today: &str,
) -> Option<reads::LockerExpiryAlert> {
    if let Some((year, month, day)) =
        centraid_vault::commands::locker::schema::month_last_day(&alert.expires_on)
    {
        alert.expires_on = format!("{year:04}-{month:02}-{day:02}");
    }
    let begins = (9 * 60 - alert.offset_min).div_euclid(24 * 60);
    (crate::kit::civil::plus_days(&alert.expires_on, begins)?.as_str() <= today).then_some(alert)
}

struct ExpiryAlertsRoom;

impl RoomScreen for ExpiryAlertsRoom {
    fn key(&self) -> String {
        ALERTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let mut alerts = match b.run(&reads::EXPIRY_ALERTS, &Args::new().text("today", &today)) {
            Ok(ans) => ans
                .rows
                .into_iter()
                .filter_map(|alert| due_expiry(alert, &today))
                .collect::<Vec<_>>(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, ALERTS)
                    .title(&words::alerts_title(EN))
                    .secure()
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if alerts.is_empty() {
            vec![blocks::empty(
                glyph("Bell", "app.locker"),
                &words::alerts_empty_title(EN),
                &words::alerts_empty_body(EN),
                None,
            )]
        } else {
            let now = centraid_vault::clock::format_iso_ms(b.door.now_ms());
            alerts.sort_by(|a, b| (&a.expires_on, &a.title).cmp(&(&b.expires_on, &b.title)));
            let mut shown = std::collections::BTreeSet::new();
            alerts.retain(|alert| shown.insert(alert.field_id.clone()));
            let rows: Vec<wire::RoomBlock> = alerts
                .iter()
                .map(|a| {
                    let snooze_menu = blocks::menu(
                        &format!("alert/{}/menu", a.id),
                        vec![blocks::menu_section(
                            "",
                            vec![blocks::menu_item(
                                &mut b.sel,
                                &format!("alert/{}/snooze", a.id),
                                &words::alert_snooze(EN),
                                Handler::Tag(format!("snooze:{}:{}", a.item_id, a.field_id)),
                            )],
                        )],
                        &mut b.sel,
                    );
                    let date = crate::kit::civil::plain_date(EN, &a.expires_on, &today);
                    let said = if a.expires_on < today {
                        words::card_expired(EN)
                    } else {
                        words::card_expires(EN)
                    };
                    let mut meta = fill(&said, &[("date", &date)]);
                    if a.snoozed_until.as_ref().is_some_and(|until| *until > now) {
                        meta = format!("{meta} · {}", words::alert_snoozed_meta(EN));
                    }
                    blocks::row(
                        &mut b.sel,
                        &format!("alert/{}", a.id),
                        &a.title,
                        Handler::Open(format!("locker/item/{}", a.item_id)),
                    )
                    .meta(&meta)
                    .menu(snooze_menu)
                    .into_block()
                })
                .collect();
            vec![
                blocks::section(&mut b.sel, "section/alerts", &words::alerts_title(EN))
                    .blocks(rows)
                    .into_block(),
            ]
        };

        room(wire::RoomKind::PushedPage, ALERTS)
            .title(&words::alerts_title(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some((item, field)) = tag
            .strip_prefix("snooze:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return Outcome::default();
        };
        let until = centraid_vault::clock::format_iso_ms(e.door.now_ms() + 3_600_000);
        match e.door.act(&Act::new(
            "alert.snooze",
            json!({ "entity_id": item, "field_id": field, "until": until }),
        )) {
            Ok(done) => Outcome::done(&words::alert_snoozed(EN), done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

const MASK: &str = "••••••••";

struct EarlierVersionsRoom {
    id: String,
}

impl RoomScreen for EarlierVersionsRoom {
    fn key(&self) -> String {
        format!("locker/item/{}/versions", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let versions = match b.run(
            &entity_reads::EARLIER_VERSIONS,
            &Args::new().text("id", &self.id),
        ) {
            Ok(ans) => ans.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::versions_title(EN))
                    .secure()
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if versions.is_empty() {
            vec![blocks::empty(
                glyph("History", "app.locker"),
                &words::versions_empty_title(EN),
                &words::versions_empty_body(EN),
                None,
            )]
        } else {
            let created = b
                .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .map(|meta| meta.created_at);
            let title = b
                .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .map(|meta| meta.title)
                .unwrap_or_default();
            let mut days: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
            for at in 0..=versions.len() {
                let seq = at.checked_sub(1).map(|at| versions[at].seq);
                let since = super::versions::began_at(&versions, at, created.as_deref());
                let line = match versions.get(at) {
                    None => fill(
                        &shared::history_added(EN),
                        &[("noun", &words::history_noun(EN))],
                    ),
                    Some(older) => match b.door.locker_earlier_preview(&self.id, older.seq, seq) {
                        Ok(preview) => {
                            let newer_title = match seq {
                                Some(_) => super::versions::title_in(&versions[at - 1].state),
                                None => title.clone(),
                            };
                            change_line(&preview, &newer_title)
                        }
                        Err(refused) => {
                            return room(wire::RoomKind::PushedPage, &self.key())
                                .title(&shared::history_title(EN))
                                .secure()
                                .back(&mut b.sel, &words::title(EN))
                                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                                .build();
                        }
                    },
                };
                let tail = seq.map_or_else(|| "current".to_owned(), |seq| seq.to_string());
                let heading = super::timeline::day_heading(b.door, &since);
                let mut row = match seq {
                    Some(seq) => blocks::row(
                        &mut b.sel,
                        &format!("rev/{tail}"),
                        &line,
                        Handler::Open(format!("locker/item/{}/versions/{seq}", self.id)),
                    )
                    .chevron(),
                    None => blocks::still_row(&mut b.sel, "rev/current", &line)
                        .meta(&shared::history_current(EN)),
                };
                row = row.strong_title().trailing(
                    &super::timeline::clock(b.door, &since),
                    wire::RoomTone::Neutral,
                );
                let row = row.into_block();
                match days.last_mut() {
                    Some((day, rows)) if *day == heading => rows.push(row),
                    _ => days.push((heading, vec![row])),
                }
            }
            let mut out: Vec<wire::RoomBlock> = days
                .into_iter()
                .enumerate()
                .map(|(at, (heading, rows))| {
                    blocks::section(&mut b.sel, &format!("section/day/{at}"), &heading)
                        .style(wire::RoomSectionStyle::Eyebrow)
                        .blocks(rows)
                        .into_block()
                })
                .collect();
            out.push(blocks::prose(&words::versions_hidden_note(EN)));
            out
        };

        let parent = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.title)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| words::title(EN));
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::versions_title(EN))
            .secure()
            .back(&mut b.sel, &parent)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

fn change_line(preview: &super::door::LockerEarlierPreview, newer_title: &str) -> String {
    let mut phrases = Vec::new();
    if !preview.title.is_empty() && preview.title != newer_title {
        phrases.push(fill(
            &shared::history_renamed(EN),
            &[("title", &preview.title)],
        ));
    }
    for label in &preview.added {
        phrases.push(fill(&shared::history_field_added(EN), &[("label", label)]));
    }
    for field in preview.fields.iter().filter(|field| field.changed) {
        phrases.push(fill(
            &shared::history_changed(EN),
            &[("label", &field.label)],
        ));
    }
    super::versions::joined_changes(&phrases)
}

struct LockerVersionPreviewRoom {
    id: String,
    seq: i64,
    live_revision_seq: Option<i64>,
    revealed: BTreeMap<(i64, String), zeroize::Zeroizing<String>>,
    reveal_targets: std::collections::BTreeSet<(i64, String)>,
}

impl RoomScreen for LockerVersionPreviewRoom {
    fn key(&self) -> String {
        format!("locker/item/{}/versions/{}", self.id, self.seq)
    }

    fn clear_ephemeral(&mut self) {
        self.revealed.clear();
        self.reveal_targets.clear();
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let live_revision_seq = b
            .run(
                &entity_reads::REVISION_HEAD,
                &Args::new().text("id", &self.id),
            )
            .ok()
            .and_then(|answer| answer.rows.first().map(|row| row.seq));
        if self.live_revision_seq != live_revision_seq {
            self.revealed.clear();
            self.live_revision_seq = live_revision_seq;
        }
        self.reveal_targets.clear();
        let preview = match b.door.locker_earlier_preview(&self.id, self.seq, None) {
            Ok(preview) => preview,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::versions_title(EN))
                    .secure()
                    .back(&mut b.sel, &words::versions_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let versions = b
            .run(
                &entity_reads::EARLIER_VERSIONS,
                &Args::new().text("id", &self.id),
            )
            .map(|answer| answer.rows)
            .unwrap_or_default();
        let created = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.created_at);
        let since = versions
            .iter()
            .position(|version| version.seq == self.seq)
            .map(|at| super::versions::began_at(&versions, at + 1, created.as_deref()))
            .unwrap_or_default();
        let protected_file = words::item_file_hidden(EN);
        let mut fields = Vec::new();
        for field in &preview.fields {
            let shown_date = stored_date(field.value.as_deref().unwrap_or_default());
            let has_secret = (field.kind == "sealed" && field.revealable) || field.kind == "otp";
            let secret_file = field.kind == "file";
            let target = (self.seq, field.id.clone());
            let mut fact = blocks::fact(
                &field.label,
                if has_secret {
                    MASK
                } else if secret_file {
                    &protected_file
                } else if field.kind == "date" {
                    &shown_date
                } else {
                    field.value.as_deref().unwrap_or_default()
                },
                if has_secret || secret_file {
                    wire::RoomFactKind::Secret
                } else if field.kind == "date" {
                    wire::RoomFactKind::Date
                } else if field.kind == "url" {
                    wire::RoomFactKind::Link
                } else {
                    wire::RoomFactKind::Text
                },
            );
            fact.sealed = has_secret || secret_file;
            if field.revealable {
                self.reveal_targets.insert(target.clone());
                if let Some(value) = self.revealed.get(&target) {
                    fact.value = value.as_str().to_owned();
                    fact.sealed = false;
                    fact.reveal_selector_id = b.sel.on(
                        format!("history/{}/{}/hide", self.seq, field.id),
                        Handler::Tag(format!("locker:history-hide:{}:{}", self.seq, field.id)),
                    );
                } else {
                    fact.reveal_selector_id = b.sel.on(
                        format!("history/{}/{}", self.seq, field.id),
                        Handler::Tag(format!("locker:history-reveal:{}:{}", self.seq, field.id)),
                    );
                }
            }
            if field.changed {
                fact.changed = true;
                fact.note = shared::history_gone(EN);
            }
            fields.push(fact);
        }
        let mut name = blocks::section(&mut b.sel, "section/name", &preview.title);
        if !fields.is_empty() {
            let facts = blocks::text_key_facts(
                fields,
                &words::code_copy(EN),
                &words::fact_show(EN),
                &words::fact_hide(EN),
            );
            name = name.block(facts);
        }
        let mut content = vec![name.into_block()];
        if !preview.passkeys.is_empty() {
            let rows = preview
                .passkeys
                .iter()
                .map(|passkey| {
                    blocks::still_row(
                        &mut b.sel,
                        &format!("passkey/{}", passkey.rp_id),
                        &passkey.rp_id,
                    )
                    .meta(passkey.display_name.as_deref().unwrap_or_default())
                    .into_block()
                })
                .collect::<Vec<_>>();
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/passkeys",
                    &words::item_passkeys_heading(EN),
                )
                .blocks(rows)
                .into_block(),
            );
        }
        let mut restore = blocks::action(
            &mut b.sel,
            "version/restore",
            &shared::restore_version(EN),
            "",
            Handler::Act(
                Act::new(
                    "history.restore_version",
                    json!({ "id": self.id, "seq": self.seq }),
                )
                .then_back(),
            ),
        );
        restore.primary = true;
        content.push(
            blocks::section(&mut b.sel, "section/version-foot", "")
                .pinned()
                .ruled()
                .block(blocks::footer(&shared::history_restore_line(EN)))
                .block(blocks::action_pills(vec![restore]))
                .into_block(),
        );
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&super::timeline::page_title(b.door, &since))
            .subtitle(&shared::history_read_only(EN))
            .secure()
            .back(&mut b.sel, &shared::history_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(rest) = tag.strip_prefix("locker:history-reveal:") {
            let Some((seq, field_id)) = rest.split_once(':') else {
                return Outcome::default();
            };
            let Ok(seq) = seq.parse::<i64>() else {
                return Outcome::default();
            };
            let target = (seq, field_id.to_owned());
            if !self.reveal_targets.contains(&target) {
                return Outcome::default();
            }
            if let Input::Effect(result) = input {
                return match &result.outcome {
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.cancelled => {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.no_passcode => {
                        Outcome::refuse(&words::wall_no_passcode(EN))
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(owner)) if owner.passed => {
                        if e.door.locker_unlock().is_err() {
                            return Outcome::refuse(&words::wall_unlock_failed(EN));
                        }
                        match e.door.locker_reveal_earlier_field(&self.id, seq, field_id) {
                            Ok(value) => {
                                self.revealed.insert(target, value);
                                Outcome::default()
                            }
                            Err(_) => Outcome::refuse(&words::wall_unlock_failed(EN)),
                        }
                    }
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled =>
                    {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Owner(_)) => {
                        let _ = e.door.locker_unlock_failed();
                        Outcome::refuse(&words::wall_unlock_failed(EN))
                    }
                    _ => Outcome::refuse(&words::wall_unlock_failed(EN)),
                };
            }
            if matches!(input, Input::Tap) {
                return Outcome::effect(
                    tag,
                    wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
                        reason: words::item_reveal_note(EN),
                        ..wire::ShellOwnerCheck::default()
                    }),
                );
            }
        }
        if let Some(rest) = tag.strip_prefix("locker:history-hide:")
            && let Some((seq, field_id)) = rest.split_once(':')
            && let Ok(seq) = seq.parse::<i64>()
        {
            self.revealed.remove(&(seq, field_id.to_owned()));
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct LockerTrash {
    loaded: usize,
}

impl LockerTrash {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

/// The confirm before an export: what leaves, that it leaves unencrypted, and where it goes.
struct LockerExport;

impl RoomScreen for LockerExport {
    fn key(&self) -> String {
        EXPORT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, EXPORT)
            .title(&words::export_title(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN));
        let items = match b.run(&reads::COUNTS, &Args::new()) {
            Ok(answer) => answer.rows.first().map_or(0, |counts| counts.all),
            Err(refused) => {
                return page
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let leaves = words::export_items(EN, u64::try_from(items).unwrap_or_default());
        let facts = blocks::facts(vec![
            blocks::noted(
                blocks::fact(&words::export_leaves(EN), &leaves, wire::RoomFactKind::Text),
                &words::export_what_note(EN),
            ),
            blocks::fact(
                &words::export_format(EN),
                &words::export_format_json(EN),
                wire::RoomFactKind::Text,
            ),
            blocks::noted(
                blocks::fact(
                    &words::export_where_label(EN),
                    &words::export_where(EN),
                    wire::RoomFactKind::Text,
                ),
                &words::export_where_note(EN),
            ),
        ]);
        let mut write = blocks::action(
            &mut b.sel,
            "export/write",
            &words::export_write(EN),
            "",
            Handler::Tag("export:write".to_owned()),
        );
        write.primary = true;
        write.enabled = items > 0;
        let content = vec![
            blocks::warning("AlertCircle", &words::export_warning(EN)),
            facts,
        ];
        page.foot(write)
            .foot_text(&words::export_confirm_note(EN), "")
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if tag == "export:write" {
            return super::export::ask(
                "locker.export",
                serde_json::json!({ "confirm": true, "device_passcode": true }),
                &shared::owner_reason_export(EN),
            );
        }
        Outcome::default()
    }
}

impl RoomScreen for LockerTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = match b.reload(&reads::TRASH, &Args::new(), self.page_size()) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .secure()
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if page.rows.is_empty() {
            vec![blocks::empty(
                glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomTrashRow> = page
                .rows
                .iter()
                .map(|item| {
                    let title = if item.title.is_empty() {
                        shared::trash_untitled(EN)
                    } else {
                        item.title.clone()
                    };
                    let meta = super::said::trash_line(EN, b.door, &item.purge_at);
                    blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", item.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [item.id] }))),
                        Handler::Open(format!("locker/trash/purge/{}", item.id)),
                    )
                })
                .collect();
            let empty_action = Some(blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("locker/trash/empty".to_owned()),
            ));
            let mut trash = blocks::trash(blocks::glyph("Key", "locker"), rows, empty_action);
            if page.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/next", "trash");
            }
            vec![blocks::trash_block(trash)]
        };

        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .secure()
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("locker/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = fill(
            &shared::trash_purge_title(EN),
            &[("noun", &shared::trash_noun_item(EN))],
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &words::trash_purge_body(EN),
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("purge:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .secure()
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "purge:confirm" {
            return Outcome::default();
        }
        match e
            .door
            .act(&Act::new("entity.purge", json!({ "id": self.id })))
        {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "locker/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("empty:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_title(EN))
            .secure()
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "empty:confirm" {
            return Outcome::default();
        }
        match e.door.act(&Act::new(
            "entity.empty_trash",
            json!({ "kind": "locker_item" }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn code_block(
    sel: &mut Sel,
    field_id: &str,
    code: &centraid_core::rooms::LockerCode,
) -> wire::RoomBlock {
    let digits = grouped_code(&code.code);
    let label = words::code_label(EN);
    let spoken: String = code
        .code
        .chars()
        .map(String::from)
        .collect::<Vec<_>>()
        .join(" ");
    blocks::block(wire::room_block::Kind::LockerCode(wire::RoomLockerCode {
        a11y_label: fill(
            &words::code_said(EN),
            &[
                ("label", &label),
                ("digits", &spoken),
                ("seconds", &code.remaining_seconds.to_string()),
            ],
        ),
        label,
        code: digits,
        seconds_left: code.remaining_seconds,
        period_seconds: 30,
        copy_label: words::code_copy(EN),
        copy_selector_id: sel.on(
            format!("field/{field_id}/copy"),
            Handler::Tag(format!("copy:{field_id}")),
        ),
        refresh_selector_id: sel.on(
            format!("field/{field_id}/refresh"),
            Handler::Tag("code:refresh".to_owned()),
        ),
    }))
}

/// `26 Nov 2026`: the footer's day, in the vault's own time zone.
fn dated_with_year(door: &dyn super::door::Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    match (local.get(..10), local.get(..4)) {
        (Some(day), Some(year)) => fill(
            &words::item_day_year(EN),
            &[
                ("day", &crate::kit::civil::short_date(EN, day)),
                ("year", year),
            ],
        ),
        _ => instant.to_owned(),
    }
}

/// "Linked to" always carries its Add link row: a Locker item is linked by hand to an account, a
/// place or a person, and only here.
fn linked_with_add(
    b: &mut Build<'_>,
    id: &str,
    linked: Option<wire::RoomBlock>,
) -> wire::RoomBlock {
    let mut items = match linked.and_then(|block| block.kind) {
        Some(wire::room_block::Kind::Linked(linked)) => linked.items,
        _ => Vec::new(),
    };
    items.push(
        blocks::row(
            &mut b.sel,
            "linked/add",
            &shared::link_add_row(EN),
            Handler::Open(super::person_links::picker_route(
                super::person_links::Tie::LinkedTo,
                id,
            )),
        )
        .mark(blocks::glyph_mark("Plus", ""))
        .build(),
    );
    blocks::linked(items)
}

fn initial_of(title: &str) -> String {
    title
        .chars()
        .find(|character| character.is_alphanumeric())
        .map(|character| character.to_uppercase().collect())
        .unwrap_or_default()
}

fn grouped_code(code: &str) -> String {
    if code.len() == 6 && code.is_ascii() {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_owned()
    }
}
