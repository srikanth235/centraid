use super::mint_uuid_v7;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, locker as reads};
use centraid_domain::read::{Answer, Args};
use centraid_vault::model::fold_label;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

use super::blocks::{self, glyph};
use super::changes;
use super::field::Fields;
use super::first;
use super::form::{self, Explicit, Given, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::locker_import as import;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use super::{locker_files as files, locker_make as make, locker_scan as scan};
use crate::strings::{
    Locale, calendar, fill, home as home_words, locker as words, naming, people, shared,
};
use centraid_vault::commands::locker::schema::{built_in, built_ins, is_month_key, normalise_date};
use centraid_vault::commands::locker::{
    BuiltIn, ITEM_TYPES, PLAIN_VALUE_BUDGET_BYTES, URL_MATCH_MODES, expiry_display, field_id_of,
    is_sealed_kind,
};
use centraid_vault::lookups::LockerType;

pub const LOCKER: &str = "locker";
pub const NEW_ITEM: &str = "locker/new";
pub const ALERTS: &str = "locker/alerts";
pub const TRASH: &str = "locker/trash";
pub const EXPORT: &str = "locker/export";

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 200;
/// Where added fields begin, past every place a type's own fields take.
const ADDED_FROM: usize = 100;
const PICK_TYPE: &str = "locker/pick/type/";
const ADD_FIELD: &str = "locker/pick/field";
const ADDED_KINDS: [&str; 5] = ["text", "sealed", "date", "url", "otp"];
const EVERYDAY_TYPES: [LockerType; 5] = [
    LockerType::Login,
    LockerType::Password,
    LockerType::Card,
    LockerType::Wifi,
    LockerType::Note,
];
const PERSONAL_TYPES: [LockerType; 5] = [
    LockerType::Identity,
    LockerType::Passport,
    LockerType::DrivingLicence,
    LockerType::Membership,
    LockerType::Document,
];
const WORK_TYPES: [LockerType; 5] = [
    LockerType::BankAccount,
    LockerType::CryptoWallet,
    LockerType::SoftwareLicence,
    LockerType::ApiCredential,
    LockerType::SshKey,
];

fn committed_pop(done: super::door::Done) -> Outcome {
    if !done.supersedes_undo {
        return Outcome::pop();
    }
    let mut outcome = Outcome::done(&done.sentence, done.undo);
    outcome.nav = super::screen::Nav::Pop;
    outcome
}

pub(super) fn stored_date(value: &str, today: &str) -> String {
    if value.len() == 7 {
        return expiry_display(value).unwrap_or_else(|| value.to_owned());
    }
    crate::kit::civil::short(EN, value.get(..10).unwrap_or(value), today)
}

fn reminds(field_key: Option<&str>) -> bool {
    field_key.is_none_or(|key| matches!(key, "expiry" | "expires"))
}

fn date_entry(b: &mut Build<'_>, name: &str, label: &str, value: &str) -> wire::RoomField {
    form::moment(&mut b.sel, b.door, name, label, form::When::Day(value))
        .when_empty(&calendar::quick_choose_date(EN))
        .removable()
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
        .exact(ADD_FIELD, || {
            Box::new(AddFieldSheet {
                kind: "text",
                dirty: false,
            })
        })
        .exact(make::MAKE, || Box::new(make::Make::new()))
        .exact(ALERTS, || Box::new(ExpiryAlertsRoom))
        .exact(EXPORT, || Box::new(LockerExport))
        .exact(import::CHOOSE, || Box::new(import::ChooseFile::default()))
        .exact(import::REVIEW, || Box::new(import::ReviewImport))
        .exact(import::ALL, || Box::new(import::ImportList::items()))
        .exact(import::CHANGES, || Box::new(import::ImportList::changes()))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix(files::ADD) {
                return Some(Box::new(files::AddFile::to(id)));
            }
            if let Some(code) = key.strip_prefix("locker/type/") {
                return Some(Box::new(LockerKindRoom::of(code)?));
            }
            if let Some(code) = key.strip_prefix(PICK_TYPE) {
                return Some(Box::new(LockerTypeSheet {
                    id: None,
                    current: Some(code.to_owned()),
                }));
            }
            if let Some(code) = key.strip_prefix("locker/new/") {
                return Some(Box::new(LockerItemForm::new_of(code)?));
            }
            if let Some(rest) = key.strip_prefix("locker/item/") {
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(LockerItemForm::edit_item(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/type") {
                    return Some(Box::new(LockerTypeSheet {
                        id: Some(id.to_owned()),
                        current: None,
                    }));
                }
                if let Some((item_id, passkey_id)) = rest.split_once("/passkey/")
                    && let Some(passkey_id) = passkey_id.strip_suffix("/rename")
                {
                    return Some(Box::new(PasskeyRenameForm::new(
                        item_id.to_owned(),
                        passkey_id.to_owned(),
                    )));
                }
                if let Some(rename) = files::RenameFile::of(rest) {
                    return Some(Box::new(rename));
                }
                if let Some((id, seq)) = rest.rsplit_once("/versions/")
                    && let Ok(seq) = seq.parse::<i64>()
                {
                    return Some(Box::new(LockerVersionPreviewRoom {
                        id: id.to_owned(),
                        seq,
                        live_revision_seq: None,
                        revealed: BTreeMap::new(),
                        reveal_targets: BTreeSet::new(),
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

pub(super) fn type_label(code: &str) -> String {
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

/// The address a website opens at: `https://` unless it names its own web scheme.
pub(super) fn website(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() || address.contains(char::is_whitespace) {
        return None;
    }
    let (scheme, rest) = match address.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None if address.contains('.') => ("https".to_owned(), address),
        None => return None,
    };
    if !matches!(scheme.as_str(), "https" | "http") {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    (!host.is_empty()).then(|| format!("{scheme}://{host}{tail}"))
}

fn opens(field: &reads::LockerFieldMeta) -> Option<String> {
    if field.kind != "url" || field.match_mode.as_deref() == Some("regex") {
        return None;
    }
    field.value_text.as_deref().and_then(website)
}

/// A card's digits as they stand on the card: 4-6-5 for fifteen, else by four.
fn grouped_card(value: &str) -> String {
    let digits: Vec<char> = value.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if digits.len() < 12 || !digits.iter().all(char::is_ascii_digit) {
        return value.to_owned();
    }
    let ends: &[usize] = if digits.len() == 15 {
        &[4, 10]
    } else {
        &[4, 8, 12, 16]
    };
    let mut grouped = String::with_capacity(digits.len() + ends.len());
    for (at, digit) in digits.iter().enumerate() {
        if ends.contains(&at) {
            grouped.push(' ');
        }
        grouped.push(*digit);
    }
    grouped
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

fn locker_band(sel: &mut Sel, active_tab: &str, unlocked: bool) -> wire::RoomBand {
    let tabs = vec![frame::tab(
        sel,
        "tab/items",
        &words::tab_items(EN),
        "Key",
        active_tab == LOCKER,
    )];
    let to = |page: &str| {
        if unlocked {
            Handler::Open(page.to_owned())
        } else {
            Handler::Tag(format!("locker:then:{page}"))
        }
    };
    let mut more_items = vec![super::more::row(
        sel,
        "more/alerts",
        &words::more_alerts(EN),
        &words::more_alerts_meta(EN),
        "Bell",
        to(ALERTS),
    )];
    if unlocked {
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
            "more/import",
            &words::import_entry(EN),
            &words::import_entry_meta(EN),
            "Download",
            Handler::Open(import::CHOOSE.to_owned()),
        ));
        more_items.push(super::more::row(
            sel,
            "more/export",
            &shared::export_entry(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ));
    }
    more_items.push(super::more::trash(sel, to(TRASH)));
    let more_menu = super::more::sheet(sel, &words::title(EN), Vec::new(), more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        unlocked.then_some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn ask_to_unlock() -> Outcome {
    ask_to_unlock_as("locker:unlock")
}

pub(super) fn ask_to_unlock_as(tag: &str) -> Outcome {
    owner_check(tag, words::wall_reason(EN))
}

pub(super) fn owner_check(tag: &str, reason: String) -> Outcome {
    Outcome::effect(
        tag,
        wire::shell_effect::Kind::OwnerCheck(wire::ShellOwnerCheck {
            reason,
            cancel: false,
        }),
    )
}

/// To the phone's own page for a screen lock, and what is said when it does not open.
pub(super) fn screen_lock_settings(tag: &str, input: &Input) -> Outcome {
    match input {
        Input::Tap => Outcome::effect(
            tag,
            wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
                system: "screen_lock".to_owned(),
                choose: false,
            }),
        ),
        Input::Effect(result)
            if matches!(
                result.outcome,
                Some(wire::shell_effect_result::Outcome::Failed(_))
            ) =>
        {
            Outcome::refuse(&words::wall_settings_unavailable(EN))
        }
        _ => Outcome::default(),
    }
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

/// Neither tags nor links: a Locker item never shows in another app.
fn locker_menu<'a>(sel: &'a mut Sel, at: &str, id: &str, starred: bool) -> ItemMenu<'a> {
    let page = format!("locker/item/{id}");
    ItemMenu::new(sel, at, id)
        .star(starred)
        .own(
            "type",
            &words::item_change_type(EN),
            "SwitchVert",
            Handler::Open(format!("{page}/type")),
        )
        .history(&page)
}

fn item_row(
    sel: &mut Sel,
    at: &str,
    item: &reads::LockerItemSummary,
    selecting: bool,
    selected: bool,
    today: &str,
) -> wire::RoomBlock {
    let id = &item.id;
    let menu = locker_menu(
        sel,
        &format!("{at}/{id}/menu"),
        id,
        item.starred_at.is_some(),
    )
    .select(id)
    .trash(item_menu::to_trash(id, false))
    .build();
    let tap = if selecting {
        Handler::Pick(id.clone())
    } else {
        Handler::Open(format!("locker/item/{id}"))
    };
    let mut row = item_look(sel, &format!("{at}/{id}"), item, tap, today).selected(selected);
    if !selecting {
        row = row.menu(menu).swipe(
            sel,
            &format!("{at}/{id}/swipe"),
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

/// What a Locker row says, without its menu and swipe. Only Locker's own pages draw it.
pub(super) fn item_look(
    sel: &mut Sel,
    key: &str,
    item: &reads::LockerItemSummary,
    tap: Handler,
    today: &str,
) -> blocks::Row {
    let expires = item.card_expiry.as_deref().map(|date| {
        fill(
            &words::card_expires(EN),
            &[("date", &stored_date(date, today))],
        )
    });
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
    let mut row = blocks::row(sel, key, &item.title, tap)
        .mark(item_mark(&item.title))
        .meta(&meta);
    if item.has_code {
        row = row.chip(blocks::chip(&words::chip_code(EN), wire::RoomTone::Neutral));
    }
    row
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

fn only(item_type: &str, codes: bool) -> Args {
    Args::new()
        .text("item_type", item_type)
        .int("codes_only", i64::from(codes))
}

fn items_section(
    b: &mut Build<'_>,
    page: &Answer<reads::LockerItemSummary>,
    at: &str,
    heading: &str,
) -> wire::RoomBlock {
    let today = b.door.today();
    let selecting = b.ui.selecting();
    let rows: Vec<wire::RoomBlock> = page
        .rows
        .iter()
        .map(|item| {
            let picked = b.ui.is_picked(&item.id);
            item_row(&mut b.sel, at, item, selecting, picked, &today)
        })
        .collect();
    let mut section = blocks::section(&mut b.sel, "section/items", heading).blocks(rows);
    if page.next.is_some() {
        section = section.next_page(&mut b.sel, "section/items/next");
    }
    section.into_block()
}

/// A starred row can be outside the first alphabetical page. Keep the picked row visible
/// when selection replaces the Starred section, until the ordinary page includes it.
fn keep_picked_stars(b: &mut Build<'_>, page: &mut Answer<reads::LockerItemSummary>) {
    if b.ui.picked_count() == 0 {
        return;
    }
    let mut missing: BTreeSet<String> = b.ui.picked().map(str::to_owned).collect();
    for item in &page.rows {
        missing.remove(&item.id);
        if missing.is_empty() {
            return;
        }
    }
    if let Ok(stars) = b.reload(&reads::STARRED, &Args::new(), 50) {
        page.rows.splice(
            0..0,
            stars
                .rows
                .into_iter()
                .filter(|item| missing.contains(&item.id)),
        );
    }
}

/// The first page above its items: the tiles, the logins that share a password, and Starred.
fn home_top(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
    let mut out = Vec::new();
    if let Ok(counts) = b.run(&reads::COUNTS, &Args::new())
        && let Some(counts) = counts.rows.into_iter().next()
    {
        out.push(super::locker_tiles::grid(&mut b.sel, EN, counts, TRASH));
    }
    // REUSE IS COMPUTED BY THE CORE AND NOWHERE ELSE: it compares the opened passwords in memory
    // while Locker is open, and what comes back is item ids. Nothing is indexed or stored, and when
    // none share a password nothing is said.
    let shared_ids = b.door.locker_shared_password_items().unwrap_or_default();
    if !shared_ids.is_empty() {
        out.push(
            blocks::row(
                &mut b.sel,
                "row/shared",
                &fill(
                    &words::shared_passwords(EN),
                    &[("n", &shared_ids.len().to_string())],
                ),
                Handler::Open(kind_page("shared")),
            )
            .mark(blocks::glyph_mark("Key", "app.locker"))
            .chevron()
            .into_block(),
        );
    }
    let starred = b
        .reload(&reads::STARRED, &Args::new(), 50)
        .map(|answer| answer.rows)
        .unwrap_or_default();
    if !starred.is_empty() {
        let today = b.door.today();
        let rows: Vec<wire::RoomBlock> = starred
            .iter()
            .map(|item| item_row(&mut b.sel, "starred", item, false, false, &today))
            .collect();
        out.push(
            blocks::section(&mut b.sel, "section/starred", &words::tab_starred(EN))
                .blocks(rows)
                .into_block(),
        );
    }
    out
}

const KIND_PAGES: [&str; 4] = ["codes", "card", "wifi", "shared"];

pub(super) fn kind_page(code: &str) -> String {
    format!("locker/type/{code}")
}

/// What a tile opens: the items of one kind, or the logins that share a password.
struct LockerKindRoom {
    code: &'static str,
    loaded: usize,
}

impl LockerKindRoom {
    fn of(code: &str) -> Option<Self> {
        let code = KIND_PAGES.into_iter().find(|known| *known == code)?;
        Some(Self { code, loaded: 50 })
    }

    fn title(&self) -> String {
        match self.code {
            "codes" => words::tile_codes(EN),
            "card" => words::tile_cards(EN),
            "wifi" => words::tile_wifi(EN),
            _ => words::shared_passwords_title(EN),
        }
    }

    fn items(
        &self,
        b: &mut Build<'_>,
    ) -> Result<Answer<reads::LockerItemSummary>, super::door::Refused> {
        match self.code {
            "codes" => b.selectable(&reads::ITEMS, &only("", true), self.loaded, |row| {
                (&row.id, row.starred_at.is_some())
            }),
            "shared" => {
                let mut shared: BTreeSet<_> =
                    b.door.locker_shared_password_items()?.into_iter().collect();
                b.read(&reads::ITEMS.decl);
                let mut rows = Vec::new();
                let mut next = None;
                while !shared.is_empty() {
                    let mut args = only("", false);
                    if let Some(cursor) = &next {
                        args = args.after(cursor);
                    }
                    let page = b.run(&reads::ITEMS, &args)?;
                    for item in page.rows.into_iter().filter(|item| shared.remove(&item.id)) {
                        if rows.len() == self.loaded {
                            return Ok(Answer { rows, next });
                        }
                        rows.push(item);
                    }
                    next = page.next;
                    if next.is_none() {
                        break;
                    }
                }
                Ok(Answer { rows, next: None })
            }
            item_type => b.selectable(&reads::ITEMS, &only(item_type, false), self.loaded, |row| {
                (&row.id, row.starred_at.is_some())
            }),
        }
    }

    fn nothing(&self) -> String {
        match self.code {
            "codes" => words::codes_empty(EN),
            "card" => words::cards_empty(EN),
            "wifi" => words::wifi_empty(EN),
            _ => words::shared_passwords_empty(EN),
        }
    }
}

impl RoomScreen for LockerKindRoom {
    fn key(&self) -> String {
        kind_page(self.code)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = self.title();
        let frame = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .back(&mut b.sel, &words::title(EN))
            .secure();
        if !b.door.locker_unlocked() {
            return frame
                .failed(&mut b.sel, &words::wall_title(EN), &shared::kit_retry(EN))
                .build();
        }
        let page = match self.items(b) {
            Ok(page) => page,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.list(page.rows.iter().map(|item| item.id.clone()));
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let add = match self.code {
            "card" | "wifi" => Some(format!("{NEW_ITEM}/{}", self.code)),
            "codes" => Some(NEW_ITEM.to_owned()),
            _ => None,
        };
        let blocks_out = if page.rows.is_empty() {
            let action = add.clone().map(|page| {
                blocks::action(
                    &mut b.sel,
                    "empty/add",
                    &words::item_add(EN),
                    "Plus",
                    Handler::Open(page),
                )
            });
            vec![blocks::empty(
                glyph("Lock", "app.locker"),
                &self.nothing(),
                action,
            )]
        } else {
            vec![items_section(b, &page, "row", "")]
        };
        let selected = words::selected_count(EN, picked.len() as u64);
        let selection = selection_actions(&mut b.sel, &picked, false);
        let mut frame = frame;
        if let Some(page) = add {
            frame = frame.key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::item_add(EN),
                Handler::Open(page),
            );
        }
        frame
            .selection(&mut b.sel, b.ui, &selected, selection)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct LockerItemsRoom {
    wanted: Option<&'static str>,
    loaded: usize,
    unlock_failure: String,
    forced_wall: bool,
}

impl LockerItemsRoom {
    fn locked() -> Self {
        Self {
            wanted: None,
            loaded: 50,
            unlock_failure: String::new(),
            forced_wall: false,
        }
    }

    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

/// How often the phone did not know the member, and when last.
pub(super) fn refused_line(
    door: &dyn super::door::Door,
    (count, at): (u32, Option<String>),
) -> Option<String> {
    let at = at
        .map(|at| super::said::moment(EN, door, &at))
        .unwrap_or_default();
    (count > 0).then(|| {
        fill(
            &words::wall_failed(EN),
            &[("count", &count.to_string()), ("at", &at)],
        )
    })
}

/// What a wall and its key say for the check this phone does, and the key's icon.
pub(super) fn check_words(biometry: &str) -> (String, String, &'static str) {
    match biometry {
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
    }
}

fn locked_page(b: &mut Build<'_>, wall: wire::RoomBlock) -> wire::Room {
    room(wire::RoomKind::AppPlace, LOCKER)
        .title(&words::title(EN))
        .secure()
        .band(locker_band(&mut b.sel, LOCKER, false))
        .ready(vec![wall])
        .build()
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
                .and_then(|refused| refused_line(b.door, refused));
            let failure = match (persisted_failure, self.unlock_failure.as_str()) {
                (Some(persisted), "") => persisted,
                (Some(persisted), latest) => format!("{persisted}\n{latest}"),
                (None, latest) => latest.to_owned(),
            };
            let biometry = b.door.biometry();
            if biometry == "unsecured" && b.door.platform() == "android" {
                let setup = blocks::action(
                    &mut b.sel,
                    "wall/settings",
                    &words::wall_settings(EN),
                    "",
                    Handler::Tag("locker:screen-lock".to_owned()),
                );
                let wall = blocks::wall(
                    &home_words::locker_first_title(EN),
                    &words::wall_setup(EN),
                    &words::wall_return(EN),
                    setup,
                    &failure,
                );
                return locked_page(b, wall);
            }
            let (wall_body, wall_unlock, wall_icon) = check_words(&biometry);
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
                    label: home_words::locker_first_action(EN),
                    icon: String::new(),
                    ..unlock
                };
                blocks::wall(
                    &home_words::locker_first_title(EN),
                    &home_words::locker_first_body(EN),
                    "",
                    confirm,
                    &failure,
                )
            } else {
                blocks::wall(
                    &words::wall_title(EN),
                    &wall_body,
                    &if super::shell::locker_lock_delay_ms(b.door) == 0 {
                        words::wall_relock(EN)
                    } else {
                        words::wall_relock_minute(EN)
                    },
                    unlock,
                    &failure,
                )
            };
            return locked_page(b, wall);
        }

        // Search only unlocked, indexed plaintext metadata. Never query the index from the wall.
        let term = b.ui.search_term().trim().to_owned();
        let searching = !term.is_empty();
        let page = if searching {
            super::search_view::load(b.ui, b.door, &["locker_item"], &term).map(|()| Answer {
                rows: Vec::new(),
                next: None,
            })
        } else {
            b.selectable(&reads::ITEMS, &only("", false), self.page_size(), |row| {
                (&row.id, row.starred_at.is_some())
            })
            .map_err(|refused| refused.0)
        };
        let mut page = match page {
            Ok(ans) => ans,
            Err(sentence) => {
                return room(wire::RoomKind::AppPlace, LOCKER)
                    .title(&words::title(EN))
                    .secure()
                    .band(locker_band(&mut b.sel, LOCKER, true))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };

        if searching {
            b.list(super::search_view::selectable_ids(b.ui));
        } else {
            keep_picked_stars(b, &mut page);
            b.list(page.rows.iter().map(|item| item.id.clone()));
        }
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let blocks_out = if searching {
            let found = super::search_view::rows(b, selecting);
            if found.is_empty() && !b.ui.search_pending && !b.ui.search_indexing {
                vec![blocks::no_match("app.locker", &term)]
            } else {
                found
            }
        } else if page.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::item_add(EN),
                "Plus",
                Handler::Open(NEW_ITEM.to_owned()),
            );
            let bring = blocks::action(
                &mut b.sel,
                "empty/import",
                &words::import_entry(EN),
                "",
                Handler::Open(import::CHOOSE.to_owned()),
            );
            vec![blocks::empty_or(
                glyph("Lock", "app.locker"),
                &words::items_empty_body(EN),
                Some(add),
                Some(bring),
            )]
        } else {
            let mut out = Vec::new();
            if !selecting {
                out.extend(home_top(b));
            }
            out.push(items_section(b, &page, "row", &words::tab_items(EN)));
            out
        };

        let selected_count = words::selected_count(EN, picked.len() as u64);
        let unstar = !searching
            && b.off_page_starred()
            && !picked.is_empty()
            && page
                .rows
                .iter()
                .filter(|item| b.ui.is_picked(&item.id))
                .all(|item| item.starred_at.is_some());
        let selection = selection_actions(&mut b.sel, &picked, unstar);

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
            .band(locker_band(&mut b.sel, LOCKER, true))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(tag) {
            return outcome;
        }
        if tag == "more:export" {
            return Outcome::push(EXPORT);
        }
        if tag == "locker:lock" {
            return lock_outcome(e);
        }
        if tag == "locker:screen-lock" {
            return screen_lock_settings(tag, input);
        }
        if tag == "locker:unlock" {
            if let Input::Effect(result) = input {
                let wanted = self.wanted.take();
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
                                if let Some(page) = wanted {
                                    Outcome::push(page)
                                } else if cleared > 0 {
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
                self.wanted = None;
                return ask_to_unlock();
            }
            return Outcome::default();
        }
        if let Some(page) = tag.strip_prefix("locker:then:") {
            self.wanted = [ALERTS, TRASH].into_iter().find(|known| *known == page);
            return ask_to_unlock();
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
    otp_fields: BTreeSet<String>,
    plain_values: BTreeMap<String, String>,
    websites: BTreeMap<String, String>,
    revision_seq: Option<i64>,
}

impl LockerDetailRoom {
    fn new(id: String) -> Self {
        Self {
            id,
            reprompt: false,
            revealed: BTreeMap::new(),
            otp_fields: BTreeSet::new(),
            plain_values: BTreeMap::new(),
            websites: BTreeMap::new(),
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
    fn secret_fact(
        &self,
        sel: &mut Sel,
        field: &reads::LockerFieldMeta,
        label: &str,
    ) -> wire::RoomFact {
        let field_id = field.id.as_str();
        if let Some(value) = self.revealed.get(field_id) {
            let grouped = (field.field_key.as_deref() == Some("card_number"))
                .then(|| Zeroizing::new(grouped_card(value)));
            let mut fact = blocks::fact(
                label,
                grouped.as_ref().unwrap_or(value),
                wire::RoomFactKind::Secret,
            );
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

/// Asks who holds the phone before `tag` is done, for an item that asks each time.
fn ask_again(tag: &str) -> Outcome {
    owner_check(&format!("reprompt:{tag}"), words::reprompt_reason(EN))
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
        let today = b.door.today();
        self.plain_values = fields
            .iter()
            .filter_map(|field| {
                let value = field.value_text.as_deref()?;
                let copied = if field.kind == "date" {
                    stored_date(value, &today)
                } else {
                    value.to_owned()
                };
                Some((field.id.clone(), copied))
            })
            .collect();
        self.websites = fields
            .iter()
            .filter_map(|field| Some((field.id.clone(), opens(field)?)))
            .collect();
        let reminders = field_reminders(b, &self.id);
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
        let mut hero = blocks::hero(&item.title).mark(item_mark(&item.title));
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

        let mut code_blocks = Vec::new();
        let mut own_facts = Vec::new();
        let mut added_facts = Vec::new();
        let mut notes_facts = Vec::new();
        let shows_files = b.door.can(wire::RoomShellCan::SealedFile);
        let mut file_facts = Vec::new();
        let mut held_files = Vec::new();
        let mut holds_secret = false;
        for f in &fields {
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
            let mut fact = match f.kind.as_str() {
                "otp" => {
                    if let Ok(code) = b.door.locker_otp_code(&self.id, &f.id) {
                        code_blocks.push(code_block(&mut b.sel, &f.id, &label, &code));
                        continue;
                    }
                    blocks::fact(&label, &shared::read_failed(EN), wire::RoomFactKind::Text)
                }
                "sealed" => {
                    holds_secret = true;
                    self.secret_fact(&mut b.sel, f, &label)
                }
                "file" if shows_files => {
                    held_files.push(f);
                    continue;
                }
                "file" => {
                    // A sealed capture file has no plaintext name or bytes to show.
                    let mut fact =
                        blocks::fact(&words::item_file_hidden(EN), "", wire::RoomFactKind::Secret);
                    fact.sealed = true;
                    file_facts.push(fact);
                    continue;
                }
                kind => blocks::fact_actions(
                    &mut b.sel,
                    match kind {
                        "date" => blocks::fact(
                            &label,
                            self.plain_values.get(&f.id).map_or("", String::as_str),
                            wire::RoomFactKind::Date,
                        ),
                        _ => blocks::fact(
                            &label,
                            f.value_text.as_deref().unwrap_or_default(),
                            if kind == "url" {
                                wire::RoomFactKind::Link
                            } else {
                                wire::RoomFactKind::Text
                            },
                        ),
                    },
                    &format!("field/{}", f.id),
                    self.websites
                        .contains_key(&f.id)
                        .then(|| Handler::Tag(format!("website:{}", f.id))),
                    Some(Handler::Tag(format!("copy:{}", f.id))),
                ),
            };
            if reminders.contains_key(&f.id) {
                fact.note = words::item_reminder_on(EN);
            }
            if f.field_key.as_deref() == Some("password")
                && let Some(set_at) = f
                    .value_set_at
                    .as_deref()
                    .filter(|set_at| b.door.local_day(set_at) != b.door.local_day(&item.created_at))
            {
                fact.note = fill(
                    &words::item_changed_on(EN),
                    &[("date", &super::said::day_in_line(EN, b.door, set_at))],
                );
            }
            match f.field_key.as_deref() {
                Some("notes") => notes_facts.push(fact),
                Some("recovery_codes") => added_facts.insert(0, fact),
                Some(key) if key != "alias" => own_facts.push(fact),
                _ => added_facts.push(fact),
            }
        }
        added_facts.extend(notes_facts);
        blocks_out.extend(code_blocks);
        for facts in [own_facts, added_facts] {
            if !facts.is_empty() {
                blocks_out.push(blocks::facts(facts));
            }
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
                blocks::iconed_item(
                    blocks::submenu(
                        &fill(&words::item_passkey_for(EN), &[("site", &pk.rp_id)]),
                        vec![rename, remove],
                    ),
                    "Key",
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
            .all(&reads::ITEM_TAGS, &Args::new().text("id", &self.id))
            .unwrap_or_default();
        tags.sort_by_key(|tag| tag.title.to_lowercase());
        let mut carried: Vec<wire::RoomFact> = Vec::new();
        let holds_password = fields
            .iter()
            .any(|field| field.field_key.as_deref() == Some("password"));
        if let Some(address) = fields.iter().find(|field| {
            holds_password
                && field.field_key.as_deref() == Some("url")
                && self.websites.contains_key(&field.id)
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
            blocks_out.push(blocks::inline_facts(carried));
        }

        if !held_files.is_empty() {
            blocks_out.extend(files::section(b, &self.id, &held_files));
        }
        if !file_facts.is_empty() {
            blocks_out.push(
                blocks::section(&mut b.sel, "section/files", &words::item_files_heading(EN))
                    .block(blocks::facts(file_facts))
                    .into_block(),
            );
        }

        if let Ok(atts) = b.all(
            &entity_reads::ATTACHMENTS,
            &Args::new().text("id", &self.id),
        ) {
            let rows: Vec<_> = atts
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
            blocks_out.extend(connected.linked);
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

        let mut dates = vec![blocks::fact(
            &words::item_added(EN),
            &super::said::day(EN, b.door, &item.created_at),
            wire::RoomFactKind::Date,
        )];
        if revisions.first().is_some_and(|head| head.count > 0) {
            dates.push(blocks::fact(
                &words::item_changed(EN),
                &super::said::day(EN, b.door, &item.updated_at),
                wire::RoomFactKind::Date,
            ));
        }
        blocks_out.push(blocks::inline_facts(dates));

        let add_file = (shows_files && held_files.is_empty()).then(|| {
            blocks::iconed_item(
                blocks::menu_item(
                    &mut b.sel,
                    "file/add",
                    &words::file_add(EN),
                    Handler::Open(format!("{}{}", files::ADD, self.id)),
                ),
                "Paperclip",
            )
        });
        let menu = locker_menu(&mut b.sel, "menu", &self.id, item.starred_at.is_some())
            .own_items(passkey_menus)
            .own_items(add_file)
            .own(
                "lock",
                &words::lock_action(EN),
                "Lock",
                Handler::Tag("locker:lock".to_owned()),
            )
            .trash(item_menu::to_trash(&self.id, true))
            .build();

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
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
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
            return match self.websites.get(id) {
                Some(url) => Outcome::effect(
                    "locker:website",
                    wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl { url: url.clone() }),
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
                        } else if let Some(id) = rest.strip_prefix(files::OPEN) {
                            files::show(e, &self.id, id)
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
                return ask_again(tag);
            }
            return self.perform_reveal(e, id);
        }
        if tag == files::SHOWN {
            return files::shown(input);
        }
        if let Some(id) = tag.strip_prefix(files::OPEN) {
            if self.reprompt {
                return ask_again(tag);
            }
            return files::show(e, &self.id, id);
        }
        if let Some(id) = tag.strip_prefix("hide:") {
            self.revealed.remove(id);
            return Outcome::default();
        }
        if let Some(id) = tag.strip_prefix("copy:") {
            if self.reprompt {
                return ask_again(tag);
            }
            return self.perform_copy(e, id);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct OwnFields {
    before: Vec<BuiltIn>,
    after: Vec<BuiltIn>,
}

/// A field beside the type's own: one the member added, one another type used, a second address.
struct AddedField {
    id: String,
    /// The own field of another type this was typed under.
    from: Option<&'static str>,
    kind: String,
    name: String,
    /// The row's name and plain value as saved; `None` for a field not saved yet.
    saved: Option<(String, String)>,
    match_mode: Option<String>,
    was_match_mode: Option<String>,
}

impl AddedField {
    fn new(id: String, kind: &str, name: &str) -> Self {
        Self {
            id,
            from: None,
            kind: kind.to_owned(),
            name: name.to_owned(),
            saved: None,
            match_mode: None,
            was_match_mode: None,
        }
    }

    fn name_field(&self) -> String {
        format!("added/{}/name", self.id)
    }

    fn value_field(&self) -> String {
        format!("added/{}/value", self.id)
    }

    fn sealed(&self) -> bool {
        is_sealed_kind(&self.kind)
    }
}

/// One form with every field of an item, its type's own and the added ones. A saved secret never
/// comes to it: a secret field starts empty and only what the member types replaces the saved value.
struct LockerItemForm {
    id: Option<String>,
    asked_type: Option<&'static str>,
    item_type: String,
    next_type: Option<String>,
    loaded: bool,
    dirty: bool,
    more: bool,
    expected_rev: Option<i64>,
    compromised: bool,
    was_compromised: bool,
    reprompt: bool,
    was_reprompt: bool,
    /// Each plain field's value when the form opened, by its key.
    plain: BTreeMap<String, String>,
    /// The secrets that hold a saved value, by key, and those of them the save takes away.
    stored: BTreeSet<String>,
    cleared: BTreeSet<String>,
    added: Vec<AddedField>,
    dropped: Vec<String>,
    /// Reminders held, by field id, and the ones wanted, by field key or an added field's id.
    reminders: BTreeMap<String, Vec<String>>,
    remind: BTreeMap<String, bool>,
    /// The item's first address: its row id and value.
    address: Option<(String, String)>,
    url_match_mode: Option<String>,
    was_url_match_mode: Option<String>,
    tags: Vec<String>,
    tag_limit: usize,
    drawing: bool,
    gen_length: u32,
    gen_symbols: bool,
    /// What the Generate sheet answered, until the form is drawn next.
    made: Option<Zeroizing<String>>,
    /// Secret fields whose text Rust put there, and whether it is shown as it arrives.
    given: BTreeMap<String, bool>,
}

fn sheet_form(entries: Vec<wire::RoomField>, save: Save) -> wire::RoomBlock {
    form::form(entries, Vec::new(), save)
}

fn save_keys(sel: &mut Sel, label: &str, tag: &str, dirty: bool) -> Save {
    Save::Explicit(form::explicit(
        sel,
        Explicit {
            save_label: label,
            save: Handler::Tag(tag.to_owned()),
            cancel_label: &shared::kit_cancel(EN),
            cancel: Handler::Back,
            save_enabled: true,
            dirty,
            drafted: false,
        },
    ))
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
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::item_passkey_rename(EN))
                .secure()
                .back_from(b, &words::title(EN))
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
        let save = save_keys(
            &mut b.sel,
            &shared::kit_save(EN),
            "passkey:save",
            self.dirty,
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::item_passkey_rename(EN))
            .secure()
            .ready(vec![sheet_form(vec![field], save)])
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

fn uses_address(item_type: &str) -> bool {
    matches!(
        LockerType::parse(item_type),
        Some(
            LockerType::Login
                | LockerType::Password
                | LockerType::ApiCredential
                | LockerType::SoftwareLicence
                | LockerType::Membership
                | LockerType::BankAccount
        )
    )
}

fn matches_websites(item_type: &str) -> bool {
    matches!(
        LockerType::parse(item_type),
        Some(LockerType::Login | LockerType::Password)
    )
}

fn has_several_lines(key: &str) -> bool {
    matches!(
        key,
        "notes" | "content" | "recovery_codes" | "recovery_phrase" | "private_key"
    )
}

fn own_field(item_type: &str, key: &str) -> Option<BuiltIn> {
    built_in(item_type, key).filter(|field| field.single && field.kind != "file")
}

impl LockerItemForm {
    fn new_item() -> Self {
        Self::of(None)
    }

    fn new_of(item_type: &str) -> Option<Self> {
        let known = ITEM_TYPES.into_iter().find(|code| *code == item_type)?;
        Some(Self {
            asked_type: Some(known),
            item_type: known.to_owned(),
            ..Self::of(None)
        })
    }

    fn edit_item(id: String) -> Self {
        Self::of(Some(id))
    }

    fn of(id: Option<String>) -> Self {
        Self {
            loaded: id.is_none(),
            id,
            asked_type: None,
            item_type: "login".to_owned(),
            next_type: None,
            dirty: false,
            more: false,
            expected_rev: None,
            compromised: false,
            was_compromised: false,
            reprompt: false,
            was_reprompt: false,
            plain: BTreeMap::new(),
            stored: BTreeSet::new(),
            cleared: BTreeSet::new(),
            added: Vec::new(),
            dropped: Vec::new(),
            reminders: BTreeMap::new(),
            remind: BTreeMap::new(),
            address: None,
            url_match_mode: None,
            was_url_match_mode: None,
            tags: Vec::new(),
            tag_limit: MAX_TEXT,
            drawing: false,
            gen_length: crate::kit::password::DEFAULT_LENGTH,
            gen_symbols: true,
            made: None,
            given: BTreeMap::new(),
        }
    }

    fn draw(&mut self, e: &mut Event<'_>) {
        let value = crate::kit::password::generate_secure(self.gen_length, self.gen_symbols);
        e.ui.fields.reset("password", value.as_str());
        self.given.insert("password".to_owned(), true);
        self.drawing = true;
        self.dirty = true;
    }

    /// The fields the new type lacks become added fields, so nothing typed is lost; one that came
    /// from a field the new type has goes back to it.
    fn retype(&mut self, fields: &mut Fields, now_ms: i64, next: &str) {
        let mut stay = Vec::new();
        for added in std::mem::take(&mut self.added) {
            let home = added
                .from
                .filter(|key| own_field(next, key).is_some())
                .filter(|key| fields.value(key).unwrap_or_default().is_empty())
                .filter(|_| {
                    fields
                        .value(&added.name_field())
                        .is_none_or(|name| name == added.name)
                });
            match home {
                Some(key) => self.move_value(fields, &added.value_field(), key),
                None => stay.push(added),
            }
        }
        self.added = stay;
        for field in built_ins(&self.item_type) {
            if own_field(&self.item_type, field.key).is_none()
                || own_field(next, field.key).is_some_and(|held| held.kind == field.kind)
                || fields
                    .value(field.key)
                    .unwrap_or_default()
                    .trim()
                    .is_empty()
            {
                continue;
            }
            let kind = if is_month_key(&self.item_type, field.key) {
                "text"
            } else {
                field.kind
            };
            let added = AddedField {
                from: Some(field.key),
                ..AddedField::new(mint_uuid_v7(now_ms), kind, field.label)
            };
            self.move_value(fields, field.key, &added.value_field());
            self.added.push(added);
        }
        next.clone_into(&mut self.item_type);
    }

    fn move_value(&mut self, fields: &mut Fields, from: &str, to: &str) {
        let held = Zeroizing::new(fields.value(from).unwrap_or_default().to_owned());
        fields.reset(to, held.as_str());
        fields.reset(from, "");
        self.given.insert(to.to_owned(), false);
        self.given.insert(from.to_owned(), false);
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
        let tags = b.all(&reads::ITEM_TAGS, &Args::new().text("id", id));
        let (Some(item), Some(head), Ok(fields), Ok(tags)) = (item, head, fields, tags) else {
            return;
        };
        self.item_type = item.item_type;
        self.compromised = item.compromised;
        self.was_compromised = item.compromised;
        self.reprompt = item.reprompt;
        self.was_reprompt = item.reprompt;
        self.expected_rev = Some(head);
        self.reminders = field_reminders(b, id);
        b.ui.fields.reset("title", &item.title);
        for field in fields.rows {
            let key = field.field_key.as_deref();
            if key == Some("url") && self.address.is_none() {
                let value = field.value_text.unwrap_or_default();
                b.ui.fields.reset("url", &value);
                self.address = Some((field.id, value));
                self.url_match_mode.clone_from(&field.match_mode);
                self.was_url_match_mode = field.match_mode;
                continue;
            }
            let Some(own) = key.and_then(|key| own_field(&self.item_type, key)) else {
                let value = field.value_text.unwrap_or_default();
                if self.reminders.contains_key(&field.id) {
                    self.remind.insert(field.id.clone(), true);
                }
                let added = AddedField {
                    saved: Some((field.label.clone(), value.clone())),
                    match_mode: field.match_mode.clone(),
                    was_match_mode: field.match_mode,
                    ..AddedField::new(field.id, &field.kind, &field.label)
                };
                b.ui.fields.reset(&added.value_field(), &value);
                self.added.push(added);
                continue;
            };
            if is_sealed_kind(own.kind) {
                self.stored.insert(own.key.to_owned());
            } else if let Some(value) = field.value_text {
                let value = if is_month_key(&self.item_type, own.key) {
                    expiry_display(&value).unwrap_or(value)
                } else {
                    value
                };
                b.ui.fields.reset(own.key, &value);
                if self.reminders.contains_key(&field_id_of(id, own.key)) {
                    self.remind.insert(own.key.to_owned(), true);
                }
                self.plain.insert(own.key.to_owned(), value);
            }
        }
        self.tags = tags.into_iter().map(|tag| tag.title).collect();
        self.tags.sort_by_key(|tag| tag.to_lowercase());
        // Added spaces must not push a saved list past the field limit. The
        // next edit would otherwise silently drop tags from the end.
        let spaced = self.tags.join(", ");
        let labels = if spaced.chars().count() <= MAX_TEXT {
            spaced
        } else {
            self.tags.join(",")
        };
        // Legacy lists longer than today's limit can be edited in place,
        // without allowing the list to grow beyond its saved compact length.
        self.tag_limit = MAX_TEXT.max(labels.chars().count());
        b.ui.fields.reset("tags", labels);
        self.loaded = true;
    }

    /// The type's own fields but its notes and address, as the values before the address and the
    /// ones after it.
    fn own_fields(&self) -> OwnFields {
        let mut own = built_ins(&self.item_type)
            .into_iter()
            .filter(|field| field.key != "notes")
            .filter(|field| own_field(&self.item_type, field.key).is_some())
            .peekable();
        let mut fields = OwnFields::default();
        while let Some(field) = own.next_if(|field| field.kind != "otp") {
            fields.before.push(field);
        }
        fields.after.extend(own);
        fields
    }

    /// What a new item keeps under More until it is opened.
    fn folds(&self, key: &str) -> bool {
        self.id.is_none() && matches!(key, "otp_seed" | "recovery_codes")
    }

    fn given(&self, name: &str) -> Given {
        match self.given.get(name) {
            Some(true) => Given::Shown,
            Some(false) => Given::Hidden,
            None => Given::Nothing,
        }
    }

    fn own_entry(&self, b: &mut Build<'_>, field: &BuiltIn) -> wire::RoomField {
        if is_sealed_kind(field.kind) {
            let mut secret = form::secret_entry(
                &mut b.sel,
                &mut b.ui.fields,
                field.key,
                field.label,
                self.given(field.key),
            );
            if has_several_lines(field.key) {
                secret = secret.several_lines();
            }
            if self.cleared.contains(field.key) {
                return secret.hint(&words::editor_secret_gone(EN)).build();
            }
            if self.stored.contains(field.key) {
                return secret
                    .hint(&words::editor_secret_stored(EN))
                    .clearable(&mut b.sel, field.key)
                    .build();
            }
            if field.kind == "otp" {
                secret = secret.hint(&words::editor_code_hint(EN));
            }
            return secret.build();
        }
        let month = is_month_key(&self.item_type, field.key);
        if field.kind == "date" && !month {
            let value = b.ui.fields.get_or(field.key, "").value().to_owned();
            return date_entry(b, field.key, field.label, &value);
        }
        let kind = if field.kind == "url" {
            wire::RoomTextKind::Url
        } else {
            wire::RoomTextKind::Line
        };
        let text = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            field.key,
            field.label,
            kind,
            "",
            PLAIN_VALUE_BUDGET_BYTES,
        );
        if month {
            text.hint(&words::month_year_hint(EN)).build()
        } else {
            text.build()
        }
    }

    fn own_entries(&self, b: &mut Build<'_>, field: &BuiltIn) -> Vec<wire::RoomField> {
        let mut entries = vec![self.own_entry(b, field)];
        if field.key == "password" {
            if let Some(password) = entries.first_mut() {
                password.accessory = Some(blocks::action(
                    &mut b.sel,
                    "gen/make",
                    &words::gen_make(EN),
                    "",
                    Handler::Tag("gen:make".to_owned()),
                ));
            }
            if self.drawing {
                entries.extend(self.generator(b));
            }
        }
        if field.kind == "otp"
            && let Some(code) = entries.first_mut()
        {
            code.accessory = scan::key(b, field.key);
        }
        let holds_day =
            b.ui.fields
                .value(field.key)
                .is_some_and(|value| !value.trim().is_empty());
        if field.kind == "date" && reminds(Some(field.key)) && holds_day {
            let on = self.remind.get(field.key).copied().unwrap_or(false);
            entries.push(remind_toggle(b, &format!("remind:{}", field.key), on));
        }
        entries
    }

    fn generator(&self, b: &mut Build<'_>) -> [wire::RoomField; 2] {
        let lengths = crate::kit::password::LENGTHS
            .iter()
            .map(|length| {
                let length = length.to_string();
                let chosen = length == self.gen_length.to_string();
                blocks::option(&length, &length, chosen)
            })
            .collect();
        [
            form::choice(
                &mut b.sel,
                "gen_length",
                &words::gen_length(EN),
                wire::RoomChoiceStyle::Menu,
                lengths,
            )
            .build(),
            form::toggle(
                &mut b.sel,
                "gen_symbols",
                &words::gen_symbols(EN),
                self.gen_symbols,
            )
            .build(),
        ]
    }

    fn added_group(&self, b: &mut Build<'_>, added: &AddedField) -> wire::RoomFieldGroup {
        let name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            &added.name_field(),
            &words::item_field_name(EN),
            wire::RoomTextKind::Line,
            &added.name,
            MAX_TEXT,
        )
        .hint(&words::item_field_name(EN))
        .build();
        let value_field = added.value_field();
        let mut entries = vec![name];
        match added.kind.as_str() {
            "sealed" | "otp" => {
                let hint = if added.saved.is_some() {
                    words::editor_secret_stored(EN)
                } else if added.kind == "otp" {
                    words::editor_code_hint(EN)
                } else {
                    words::item_field_value(EN)
                };
                let mut secret = form::secret_entry(
                    &mut b.sel,
                    &mut b.ui.fields,
                    &value_field,
                    &added.name,
                    self.given(&value_field),
                )
                .hint(&hint);
                if added.from.is_some_and(has_several_lines) {
                    secret = secret.several_lines();
                }
                let mut secret = secret.build();
                if added.kind == "otp" {
                    secret.accessory = scan::key(b, &value_field);
                }
                entries.push(secret);
            }
            "date" => {
                let day = b.ui.fields.get_or(&value_field, "").value().to_owned();
                entries.push(date_entry(b, &value_field, &added.name, &day));
                if !day.is_empty() {
                    let on = self.remind.get(&added.id).copied().unwrap_or(false);
                    entries.push(remind_toggle(b, &format!("remind:{}", added.id), on));
                }
            }
            "file" => {}
            kind => {
                let url = kind == "url";
                entries.push(
                    form::text(
                        &mut b.sel,
                        &mut b.ui.fields,
                        &value_field,
                        &added.name,
                        if url {
                            wire::RoomTextKind::Url
                        } else {
                            wire::RoomTextKind::Line
                        },
                        "",
                        PLAIN_VALUE_BUDGET_BYTES,
                    )
                    .hint(&words::item_field_value(EN))
                    .build(),
                );
                if url && matches_websites(&self.item_type) {
                    entries.push(match_choice(
                        b,
                        &format!("match:{}", added.id),
                        added.match_mode.as_deref(),
                    ));
                }
            }
        }
        form::group(
            &format!("added/{}", added.id),
            entries,
            Handler::Tag(format!("drop:{}", added.id)),
            &mut b.sel,
        )
    }

    fn shows_address(&self, fields: &Fields) -> bool {
        uses_address(&self.item_type)
            || self.address.is_some()
            || fields.value("url").is_some_and(|value| !value.is_empty())
    }

    fn entries(&self, b: &mut Build<'_>) -> (Vec<wire::RoomField>, usize) {
        let new = self.id.is_none();
        let mut entries = Vec::new();
        if new {
            entries.push(
                form::item_pick(
                    &mut b.sel,
                    "type",
                    &words::item_type_label(EN),
                    &type_label(&self.item_type),
                    "",
                )
                .build(),
            );
        }
        entries.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "title",
                &words::item_title_label(EN),
                wire::RoomTextKind::Line,
                "",
                MAX_TEXT,
            )
            .title()
            .build(),
        );
        let own = self.own_fields();
        let mut starts = vec!["title".to_owned()];
        let at = entries.len();
        for field in &own.before {
            entries.extend(self.own_entries(b, field));
        }
        let addressed = self.shows_address(&b.ui.fields);
        if addressed && let Some(url) = built_in(&self.item_type, "url") {
            entries.push(self.own_entry(b, &url));
        }
        let (folded, after): (Vec<&BuiltIn>, Vec<&BuiltIn>) =
            own.after.iter().partition(|field| self.folds(field.key));
        for field in after {
            entries.extend(self.own_entries(b, field));
        }
        if let Some(notes) = built_in(&self.item_type, "notes") {
            entries.push(self.own_entry(b, &notes));
        }
        starts.extend(entries.get(at).map(|field| own_name(field).to_owned()));
        let lead = entries.len();

        if new {
            entries.push(
                form::disclosure(&mut b.sel, "more", &words::field_more(EN), self.more).build(),
            );
            starts.push("more".to_owned());
        }
        if !new || self.more {
            for field in folded {
                entries.extend(self.own_entries(b, field));
            }
            if addressed && (matches_websites(&self.item_type) || self.url_match_mode.is_some()) {
                entries.push(match_choice(
                    b,
                    "url_match_mode",
                    self.url_match_mode.as_deref(),
                ));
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
                    self.tag_limit,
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
            if !new {
                starts.extend(entries.get(lead).map(|field| own_name(field).to_owned()));
            }
        }
        let starts: Vec<&str> = starts.iter().map(String::as_str).collect();
        form::cards(&mut entries, &starts);
        (entries, lead)
    }

    /// The seal of a secret typed in field `name`. `Err(None)`: the field itself says what is wrong.
    fn seal(
        e: &mut Event<'_>,
        name: &str,
        kind: &str,
        field_id: &str,
    ) -> Result<(String, String), Option<String>> {
        let typed = e.ui.fields.value(name).unwrap_or_default();
        let value = if kind == "otp" {
            match centraid_core::locker_totp::seed_of(typed) {
                Ok(seed) => Zeroizing::new(seed),
                Err(refusal) => {
                    e.ui.fields.refuse(name, refusal.sentence());
                    return Err(None);
                }
            }
        } else {
            Zeroizing::new(typed.to_owned())
        };
        e.door
            .locker_seal_field(field_id, &value)
            .map_err(|_| Some(shared::write_refused(EN)))
    }

    /// What the save sends: the fields to write and the ids of the fields to remove.
    fn changes(
        &mut self,
        e: &mut Event<'_>,
        item_id: &str,
    ) -> Result<(Vec<Value>, Vec<String>), Option<String>> {
        let mut writes = Vec::new();
        let mut removes = self.dropped.clone();
        let own = self.own_fields();
        let notes = built_in(&self.item_type, "notes");
        for field in own.before.iter().chain(&own.after).chain(notes.iter()) {
            let typed = e.ui.fields.value(field.key).unwrap_or_default();
            let field_id = field_id_of(item_id, field.key);
            if is_sealed_kind(field.kind) {
                if typed.trim().is_empty() {
                    if self.cleared.contains(field.key) {
                        removes.push(field_id);
                    }
                    continue;
                }
                let (sealed, key_id) = Self::seal(e, field.key, field.kind, &field_id)
                    .inspect_err(|_| {
                        self.more |= self.folds(field.key);
                    })?;
                writes.push(json!({
                    "field_id": field_id,
                    "field_key": field.key,
                    "value": sealed,
                    "key_id": key_id,
                    "changed": true,
                }));
                continue;
            }
            let value = typed.trim().to_owned();
            if value == self.plain.get(field.key).map_or("", String::as_str) {
                continue;
            }
            if value.is_empty() {
                removes.push(field_id);
                continue;
            }
            if is_month_key(&self.item_type, field.key) && normalise_date(&value).is_none() {
                e.ui.fields.refuse(field.key, &words::month_year_wrong(EN));
                return Err(None);
            }
            writes.push(json!({ "field_key": field.key, "value": value }));
        }
        let address =
            e.ui.fields
                .value("url")
                .unwrap_or_default()
                .trim()
                .to_owned();
        match &self.address {
            Some((id, _)) if address.is_empty() => removes.push(id.clone()),
            Some((id, before))
                if *before != address || self.url_match_mode != self.was_url_match_mode =>
            {
                writes.push(json!({
                    "field_id": id,
                    "field_key": "url",
                    "value": address,
                    "match_mode": self.url_match_mode,
                }));
            }
            None if !address.is_empty() => {
                writes.push(json!({
                    "field_id": mint_uuid_v7(e.door.now_ms()),
                    "field_key": "url",
                    "value": address,
                    "match_mode": self.url_match_mode,
                }));
            }
            _ => {}
        }
        for (at, added) in self.added.iter().enumerate() {
            let mut write = Self::added_change(e, added)?;
            if let (Some(write), None) = (&mut write, &added.saved) {
                write["position"] = json!(ADDED_FROM + at);
            }
            writes.extend(write);
        }
        Ok((writes, removes))
    }

    fn added_change(
        e: &mut Event<'_>,
        added: &AddedField,
    ) -> Result<Option<Value>, Option<String>> {
        let name_field = added.name_field();
        let name =
            e.ui.fields
                .get_or(&name_field, &added.name)
                .value()
                .trim()
                .to_owned();
        if name.is_empty() {
            e.ui.fields.refuse(&name_field, &naming::name_required(EN));
            return Err(None);
        }
        let value_field = added.value_field();
        let typed =
            e.ui.fields
                .value(&value_field)
                .unwrap_or_default()
                .trim()
                .is_empty();
        if typed && added.saved.is_none() {
            e.ui.fields
                .refuse(&value_field, &words::item_field_value_required(EN));
            return Err(None);
        }
        let mut write = json!({ "field_id": added.id, "label": name, "kind": added.kind });
        let renamed = added.saved.as_ref().is_none_or(|(label, _)| *label != name);
        if added.sealed() {
            if typed {
                return Ok(renamed.then_some(write));
            }
            let (sealed, key_id) = Self::seal(e, &value_field, &added.kind, &added.id)?;
            write["value"] = json!(sealed);
            write["key_id"] = json!(key_id);
            write["changed"] = json!(true);
            return Ok(Some(write));
        }
        let value =
            e.ui.fields
                .value(&value_field)
                .unwrap_or_default()
                .trim()
                .to_owned();
        let changed = added
            .saved
            .as_ref()
            .is_none_or(|(_, before)| *before != value);
        if changed {
            write["value"] = json!(value);
        }
        if added.match_mode != added.was_match_mode {
            write["match_mode"] = json!(added.match_mode);
        }
        let matched = added.match_mode != added.was_match_mode;
        Ok((renamed || changed || matched).then_some(write))
    }

    /// The tags the member typed: comma-separated, trimmed, each once.
    fn typed_tags(e: &Event<'_>) -> Vec<String> {
        let mut seen = BTreeSet::new();
        e.ui.fields
            .value("tags")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty() && seen.insert(fold_label(tag)))
            .map(str::to_owned)
            .collect()
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let title =
            e.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if title.is_empty() {
            e.ui.fields.refuse("title", &words::item_title_required(EN));
            return Outcome::default();
        }
        // Never commit a clipped list as a request to remove trailing tags.
        let tag_error = e.ui.fields.error("tags");
        if !tag_error.is_empty() {
            return Outcome::refuse(tag_error);
        }
        let item_id = self
            .id
            .clone()
            .unwrap_or_else(|| mint_uuid_v7(e.door.now_ms()));
        let (writes, removes) = match self.changes(e, &item_id) {
            Ok(changes) => changes,
            Err(Some(sentence)) => return Outcome::refuse(&sentence),
            Err(None) => return Outcome::default(),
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
        match self
            .save_reminders(e, &item_id)
            .and_then(|()| self.save_tags(e, &item_id))
        {
            Ok(()) => committed_pop(done),
            Err(sentence) => Outcome::refuse(&sentence),
        }
    }

    fn save_reminders(&self, e: &mut Event<'_>, item_id: &str) -> Result<(), String> {
        let own = own_dates(&self.own_fields())
            .map(|field| {
                (
                    field.key.to_owned(),
                    field.key.to_owned(),
                    field_id_of(item_id, field.key),
                )
            })
            .collect::<Vec<_>>();
        let added = self
            .added
            .iter()
            .filter(|added| added.kind == "date")
            .map(|added| (added.id.clone(), added.value_field(), added.id.clone()));
        for (wanted, name, field_id) in own.into_iter().chain(added) {
            if e.ui
                .fields
                .value(&name)
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                continue;
            }
            let wanted = self.remind.get(&wanted).copied().unwrap_or(false);
            let held = self.reminders.get(&field_id).cloned().unwrap_or_default();
            set_field_reminder(e, item_id, &field_id, &held, wanted)?;
        }
        Ok(())
    }

    fn save_tags(&self, e: &mut Event<'_>, item_id: &str) -> Result<(), String> {
        // An imported set can exceed the entry limit even without the spaces.
        // An unrelated edit must leave its associations intact.
        if e.ui.fields.get("tags").is_none_or(|field| field.seq() == 0) {
            return Ok(());
        }
        let typed = Self::typed_tags(e);
        let was: BTreeSet<_> = self.tags.iter().map(|tag| fold_label(tag)).collect();
        let now: BTreeSet<_> = typed.iter().map(|tag| fold_label(tag)).collect();
        let added = typed
            .iter()
            .filter(|tag| !was.contains(&fold_label(tag)))
            .map(|tag| ("tag.add", tag));
        let removed = self
            .tags
            .iter()
            .filter(|had| !now.contains(&fold_label(had)))
            .map(|tag| ("tag.remove", tag));
        for (verb, label) in added.chain(removed) {
            e.door
                .act(&Act::new(verb, json!({ "ids": [item_id], "label": label })))
                .map_err(|refused| refused.0)?;
        }
        Ok(())
    }
}

fn own_name(field: &wire::RoomField) -> &str {
    field
        .selector_id
        .strip_prefix("field/")
        .unwrap_or(&field.selector_id)
}

fn match_choice(b: &mut Build<'_>, name: &str, mode: Option<&str>) -> wire::RoomField {
    form::choice(
        &mut b.sel,
        name,
        &words::item_field_match_mode(EN),
        wire::RoomChoiceStyle::Menu,
        match_mode_options(mode),
    )
    .build()
}

impl RoomScreen for LockerItemForm {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("locker/item/{id}/edit"),
            None => self
                .asked_type
                .map_or_else(|| NEW_ITEM.to_owned(), |code| format!("{NEW_ITEM}/{code}")),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded
            && let Some(id) = self.id.clone()
        {
            self.load(b, &id);
        }
        if let Some(next) = self.next_type.take() {
            let now_ms = b.door.now_ms();
            self.retype(&mut b.ui.fields, now_ms, &next);
        }
        if let Some(made) = self.made.take() {
            b.ui.fields.reset("password", made.as_str());
            self.given.insert("password".to_owned(), true);
            self.dirty = true;
        }
        let new = self.id.is_none();
        let (entries, lead) = self.entries(b);
        let rows = self
            .added
            .iter()
            .map(|added| self.added_group(b, added))
            .collect::<Vec<_>>();
        let heading = if rows.is_empty() {
            String::new()
        } else {
            words::item_fields_added(EN)
        };
        let added = form::repeat(
            &mut b.sel,
            "added",
            &heading,
            rows,
            &words::item_field_add(EN),
            Handler::Open(ADD_FIELD.to_owned()),
        );
        let save = save_keys(&mut b.sel, &shared::kit_save(EN), "item:save", self.dirty);
        let form = form::ready_to_type(
            form::lead(form::form(entries, vec![added], save), lead),
            new,
        );
        let (title, content) = if new {
            (words::item_add(EN), vec![form])
        } else {
            let note = blocks::prose(&words::editor_note(EN));
            (words::item_edit(EN), vec![note, form])
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .secure()
            .ready(content)
            .build()
    }

    fn on_answer(&mut self, door: &dyn super::door::Door, answer: &str) {
        if let Some(code) = answer.strip_prefix("type:") {
            if code != self.item_type {
                self.next_type = Some(code.to_owned());
                self.dirty = true;
            }
        } else if let Some((kind, name)) = answer
            .strip_prefix("field:")
            .and_then(|field| field.split_once(':'))
        {
            let id = mint_uuid_v7(door.now_ms());
            self.added.push(AddedField::new(id, kind, name));
            self.dirty = true;
        } else if let Some(made) = answer.strip_prefix(make::MADE) {
            self.made = Some(Zeroizing::new(made.to_owned()));
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("type", _) => return Outcome::push(&format!("{PICK_TYPE}{}", self.item_type)),
            ("item:save", _) => return self.save(e),
            ("gen:make", _) if e.door.can(wire::RoomShellCan::Slider) => {
                return Outcome::push(make::MAKE);
            }
            ("gen:make", _) => {
                self.draw(e);
                return Outcome::default();
            }
            (_, Input::Tap) if tag.starts_with(scan::SCAN) => {
                let title = e.ui.fields.value("title").unwrap_or_default();
                return scan::ask(&tag[scan::SCAN.len()..], title);
            }
            (_, Input::Effect(_)) => {
                let Some(name) = tag.strip_prefix(scan::SCANNED) else {
                    return Outcome::default();
                };
                return match scan::heard(input) {
                    Ok(None) => Outcome::default(),
                    Ok(Some(seed)) => {
                        e.ui.fields.reset(name, seed.as_str());
                        self.given.insert(name.to_owned(), false);
                        self.dirty = true;
                        Outcome::say(&words::scan_taken(EN))
                    }
                    Err(why) => {
                        e.ui.fields.refuse(name, &why);
                        Outcome::default()
                    }
                };
            }
            ("more", Input::Flag(on)) => {
                self.more = *on;
                for key in ["otp_seed", "recovery_codes"] {
                    self.given.insert(key.to_owned(), false);
                }
                return Outcome::default();
            }
            ("gen_length", Input::Option(choice)) => {
                if let Ok(length) = choice.parse::<u32>()
                    && crate::kit::password::LENGTHS.contains(&length)
                {
                    self.gen_length = length;
                    self.draw(e);
                }
                return Outcome::default();
            }
            ("gen_symbols", Input::Flag(on)) => {
                self.gen_symbols = *on;
                self.draw(e);
                return Outcome::default();
            }
            ("url_match_mode", Input::Option(mode)) => {
                self.url_match_mode = (!mode.is_empty()).then(|| mode.clone());
            }
            ("compromised", Input::Flag(on)) => self.compromised = *on,
            ("reprompt", Input::Flag(on)) => self.reprompt = *on,
            (_, Input::Moment(day)) => e.ui.fields.reset(tag, day.clone()),
            (_, Input::Text(_)) => {
                self.given.remove(tag);
            }
            (_, Input::Option(mode)) => {
                let Some(id) = tag.strip_prefix("match:") else {
                    return Outcome::default();
                };
                if let Some(added) = self.added.iter_mut().find(|added| added.id == id) {
                    added.match_mode = (!mode.is_empty()).then(|| mode.clone());
                }
            }
            (_, Input::Flag(on)) => {
                let Some(key) = tag.strip_prefix("remind:") else {
                    return Outcome::default();
                };
                self.remind.insert(key.to_owned(), *on);
            }
            _ => {
                if let Some(key) = tag.strip_prefix("clear:") {
                    self.cleared.insert(key.to_owned());
                } else if let Some(id) = tag.strip_prefix("drop:")
                    && let Some(at) = self.added.iter().position(|added| added.id == id)
                {
                    let gone = self.added.remove(at);
                    e.ui.fields.reset(&gone.value_field(), "");
                    if gone.saved.is_some() {
                        self.dropped.push(gone.id);
                    }
                }
            }
        }
        self.dirty = true;
        Outcome::default()
    }
}

/// The kinds of item, for a new one (its form is answered) or a saved one (its type changes).
struct LockerTypeSheet {
    id: Option<String>,
    current: Option<String>,
}

impl RoomScreen for LockerTypeSheet {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("locker/item/{id}/type"),
            None => format!("{PICK_TYPE}{}", self.current.as_deref().unwrap_or_default()),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let (Some(id), None) = (&self.id, &self.current) {
            self.current = b
                .run(&reads::ITEM_BY_ID, &Args::new().text("id", id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .map(|item| item.item_type);
        }
        let groups = [
            ("everyday", words::types_everyday(EN), &EVERYDAY_TYPES),
            ("you", words::types_you(EN), &PERSONAL_TYPES),
            ("work", words::types_work(EN), &WORK_TYPES),
        ];
        let sections = groups
            .into_iter()
            .map(|(id, heading, types)| {
                let rows: Vec<wire::RoomBlock> = types
                    .iter()
                    .map(|item_type| {
                        let code = item_type.as_str();
                        blocks::row(
                            &mut b.sel,
                            &format!("type/{code}"),
                            &type_label(code),
                            Handler::Tag(format!("type:{code}")),
                        )
                        .selected(Some(code) == self.current.as_deref())
                        .into_block()
                    })
                    .collect();
                blocks::section(&mut b.sel, &format!("section/{id}"), &heading)
                    .blocks(rows)
                    .into_block()
            })
            .collect();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::item_type_label(EN))
            .secure()
            .back_from(b, &words::title(EN))
            .ready(sections)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(code) = tag.strip_prefix("type:") else {
            return Outcome::default();
        };
        let Some(id) = &self.id else {
            return Outcome::answer(tag);
        };
        if self.current.as_deref() == Some(code) {
            return Outcome::pop();
        }
        match e.door.act(&Act::new(
            "locker.edit_item",
            json!({ "item_id": id, "type": code }),
        )) {
            Ok(done) => committed_pop(done),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct AddFieldSheet {
    kind: &'static str,
    dirty: bool,
}

impl RoomScreen for AddFieldSheet {
    fn key(&self) -> String {
        ADD_FIELD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::item_field_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .build();
        let kinds = ADDED_KINDS
            .iter()
            .map(|kind| blocks::option(kind, &field_kind_label(kind), *kind == self.kind))
            .collect();
        let kind = form::choice(
            &mut b.sel,
            "kind",
            &words::item_field_kind(EN),
            wire::RoomChoiceStyle::List,
            kinds,
        )
        .build();
        let save = save_keys(&mut b.sel, &shared::kit_done(EN), "field:add", self.dirty);
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::item_field_add(EN))
            .secure()
            .ready(vec![form::ready_to_type(
                sheet_form(vec![name, kind], save),
                true,
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("kind", Input::Option(kind)) => {
                self.kind = ADDED_KINDS
                    .into_iter()
                    .find(|known| known == kind)
                    .unwrap_or(self.kind);
            }
            ("name", Input::Text(_)) => self.dirty = true,
            ("field:add", _) => {
                let name = e.ui.fields.value("name").unwrap_or_default().trim();
                if !name.is_empty() {
                    return Outcome::answer(&format!("field:{}:{name}", self.kind));
                }
                e.ui.fields.refuse("name", &naming::name_required(EN));
            }
            _ => {}
        }
        Outcome::default()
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
                &words::alerts_empty_body(EN),
                None,
            )]
        } else {
            let now = centraid_vault::clock::format_iso_ms(b.door.now_ms());
            alerts.sort_by(|a, b| (&a.expires_on, &a.title).cmp(&(&b.expires_on, &b.title)));
            let mut shown = BTreeSet::new();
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
                    let date = crate::kit::civil::short_in_line(EN, &a.expires_on, &today);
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

pub(super) const MASK: &str = "••••••••";

struct EarlierVersionsRoom {
    id: String,
}

impl RoomScreen for EarlierVersionsRoom {
    fn key(&self) -> String {
        format!("locker/item/{}/versions", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let versions = match b.reload(
            &entity_reads::EARLIER_VERSIONS,
            &Args::new().text("id", &self.id),
            super::versions::SHOWN + 1,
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
            let noun = words::history_noun(EN);
            for at in 0..=versions.len().min(super::versions::SHOWN) {
                let seq = at.checked_sub(1).map(|at| versions[at].seq);
                let since = &super::versions::began_at(&versions, at, created.as_deref());
                let line = match versions.get(at).map(|older| older.seq) {
                    None if versions.len() > super::versions::SHOWN => {
                        fill(&shared::history_edited(EN), &[("noun", &noun)])
                    }
                    None => fill(&shared::history_added(EN), &[("noun", &noun)]),
                    Some(older) => match b.door.locker_earlier_preview(&self.id, older, seq) {
                        Ok(preview) => {
                            let newer = at
                                .checked_sub(1)
                                .and_then(|at| serde_json::from_str(&versions[at].state).ok());
                            let newer_title =
                                newer.as_ref().map_or(title.as_str(), changes::title_of);
                            changes::line(&noun, &changed_fields(&preview, newer_title))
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
                let heading = super::timeline::day_heading(b.door, since);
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
                    &super::timeline::clock(b.door, since),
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

fn changed_fields(preview: &super::door::LockerEarlierPreview, newer_title: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    if preview.title != newer_title {
        phrases.push(changes::renamed(&preview.title));
    }
    let named = |gone: bool| -> Vec<String> {
        preview
            .fields
            .iter()
            .filter(|field| field.changed && field.gone == gone)
            .map(|field| changes::in_sentence(&field.label))
            .collect()
    };
    let added: Vec<String> = preview
        .added
        .iter()
        .map(|label| {
            fill(
                &words::history_the_field(EN),
                &[("label", &changes::in_sentence(label))],
            )
        })
        .collect();
    phrases.extend(changes::told(&added, &named(false), &named(true)));
    phrases
}

struct LockerVersionPreviewRoom {
    id: String,
    seq: i64,
    live_revision_seq: Option<i64>,
    revealed: BTreeMap<(i64, String), zeroize::Zeroizing<String>>,
    reveal_targets: BTreeSet<(i64, String)>,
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
            .reload(
                &entity_reads::EARLIER_VERSIONS,
                &Args::new().text("id", &self.id),
                super::versions::SHOWN + 1,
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
            let shown_date =
                stored_date(field.value.as_deref().unwrap_or_default(), &b.door.today());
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
            name = name.block(blocks::facts(fields));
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
            .title(&super::said::titled(EN, b.door, &since))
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

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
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

fn code_block(
    sel: &mut Sel,
    field_id: &str,
    label: &str,
    code: &centraid_core::rooms::LockerCode,
) -> wire::RoomBlock {
    let digits = grouped_code(&code.code);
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
                ("label", label),
                ("digits", &spoken),
                ("seconds", &code.remaining_seconds.to_string()),
            ],
        ),
        label: label.to_owned(),
        code: digits,
        seconds_left: code.remaining_seconds,
        period_seconds: 30,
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

pub(super) fn item_mark(title: &str) -> wire::RoomMark {
    let letter: String = title
        .chars()
        .find(|character| character.is_alphanumeric())
        .map(|character| character.to_uppercase().collect())
        .unwrap_or_default();
    blocks::initials_mark(&letter, "", false)
}

fn grouped_code(code: &str) -> String {
    if code.len() == 6 && code.is_ascii() {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_owned()
    }
}
