//! The kit's fixed words and OS-entry copy, lowered natively (#1135, moved to Rust by #1173).
//!
//! Native views write no copy: every sentence a screen shows is a finished
//! string in its Rust `ViewState`. The native kit's fixed controls use this
//! catalogue, as do the Health Connect system rationale entry and dynamic
//! accessibility labels that are needed outside a Rust `ViewState`.
//!
//! Their one source is the Rust catalogue, `crates/screens/src/strings/shared.rs`
//! (and the owning screen catalogues). This module reads each file's `catalog!`
//! block, which is data: one `plain key = ("one", "other");` row per word. It
//! is a port of the TypeScript reader it replaced and keeps its strictness:
//! a row this reader cannot parse, an escape it does not lower, a word missing
//! from the catalogue, or a template without its slot is an error, because a
//! silent empty label is the failure this table exists to prevent.
//!
//! Reading the source text rather than depending on `centraid-screens` keeps
//! this tool's compile cost where it was: `screens` pulls in the whole core.

use std::collections::BTreeMap;

use anyhow::{Result, bail};

/// The Rust catalogue the words are read from.
pub const WORDS_SOURCE: &str = "crates/screens/src/strings/shared.rs";

/// A word the kit shares with one screen's own catalogue is read from there,
/// as `<module>::<key>`, rather than spelled twice in Rust.
pub const OTHER_SOURCES: [(&str, &str); 11] = [
    ("calendar", "crates/screens/src/strings/calendar.rs"),
    ("docs", "crates/screens/src/strings/docs.rs"),
    ("home", "crates/screens/src/strings/home.rs"),
    ("backup", "crates/screens/src/strings/backup.rs"),
    ("notes", "crates/screens/src/strings/notes.rs"),
    ("follow", "crates/screens/src/strings/follow.rs"),
    ("health", "crates/screens/src/strings/health.rs"),
    ("photos", "crates/screens/src/strings/photos.rs"),
    ("reminders", "crates/screens/src/strings/reminders.rs"),
    ("room", "crates/screens/src/strings/room.rs"),
    ("widgets", "crates/screens/src/strings/widgets.rs"),
];

/// Member name to the Rust key. Exactly the words a native kit view reads; a
/// word nothing native draws stays Rust's alone.
const CONSTANTS: [(&str, &str); 121] = [
    ("ADD_ATTACHMENT", "kit_add_attachment"),
    ("ALL_DAY", "all_day"),
    ("BACK", "back"),
    ("BAND_CURRENT", "home::band_current_spoken"),
    ("BAND_HOME", "kit_band_home"),
    ("BAND_MORE", "kit_band_more"),
    ("CANCEL", "kit_cancel"),
    ("CHART_NEXT_POINT", "chart_next_point"),
    ("CHART_PREVIOUS_POINT", "chart_previous_point"),
    ("CALENDAR_STATE_OVERDUE", "calendar::calendar_state_overdue"),
    (
        "CALENDAR_STATE_TENTATIVE",
        "calendar::calendar_state_tentative",
    ),
    ("CAMERA_ROLL_LABEL", "follow::held_photos"),
    ("CLEAR_FILTERS", "kit_clear_filters"),
    ("CLEAR_SEARCH", "kit_clear_search"),
    ("CLOSE_SEARCH", "kit_close_search"),
    ("CONTACTS_LABEL", "follow::held_contacts"),
    ("CORE_REQUEST_FAILED", "core_request_failed"),
    ("DELETE", "kit_delete"),
    ("DETAILS", "kit_details"),
    ("DISMISS", "kit_dismiss"),
    ("DOC_EDITOR_BODY", "docs::field_body"),
    ("SCAN_CLEAN", "docs::scan_clean"),
    ("SCAN_ORIGINAL", "docs::scan_original"),
    ("SCAN_EDGES", "docs::scan_edges"),
    ("SCAN_ADD", "docs::scan_add"),
    ("SCAN_RETAKE", "docs::scan_retake"),
    ("SCAN_DRAG", "docs::scan_drag"),
    ("OFFICE_TEXT", "docs::office_text"),
    ("OFFICE_LAYOUT", "docs::office_layout"),
    ("OFFICE_EXTERNAL", "docs::office_external"),
    ("OFFICE_OPEN", "docs::office_open"),
    ("OFFICE_MISSING", "docs::office_missing"),
    ("OFFICE_FAILED", "docs::office_failed"),
    ("DOC_SCAN_DEFAULT_FILENAME", "docs::scan_default_filename"),
    ("DONE", "kit_done"),
    ("FLAG", "kit_flag"),
    ("FILTER", "kit_filter"),
    ("FOLDER_FALLBACK", "follow::folder_fallback"),
    (
        "FIRST_OPEN_HEALTH_CONNECT",
        "home::first_open_health_connect",
    ),
    (
        "HEALTH_CONNECT_RATIONALE_TITLE",
        "home::health_connect_rationale_title",
    ),
    (
        "HEALTH_CONNECT_RATIONALE_CONTINUE",
        "home::health_connect_rationale_continue",
    ),
    ("HEALTH_LABEL", "home::app_health"),
    ("FOLLOW_HEALTH_NOTE", "health::follow_health_note"),
    ("JUMP_TO_LETTER", "jump_to_letter"),
    ("LOADING_MORE", "kit_loading_more"),
    ("NEXT", "kit_next"),
    ("NOTE_FORMAT_MENTION", "notes::format_mention"),
    ("NOTE_HIDE_KEYBOARD", "notes::format_hide_keyboard"),
    ("JUMP_TO_SECTION", "kit_jump_to_section"),
    ("NOTE_EDITOR_TITLE", "notes::field_title"),
    ("NOTE_EDITOR_BODY", "notes::field_body"),
    ("NOTE_EDITOR_BODY_HINT", "notes::field_body_hint"),
    ("OPEN", "kit_open"),
    ("OPEN_DAY_PROMPT", "room::open_day_prompt"),
    ("OPENING", "kit_opening"),
    ("PAUSE", "kit_pause"),
    ("PENDING", "kit_pending"),
    ("PHOTO_ALL", "photos::zoom_all"),
    ("PHOTO_MONTHS", "photos::zoom_months"),
    ("PHOTO_YEARS", "photos::zoom_years"),
    ("PHOTO_NEXT", "photos::viewer_next"),
    ("PHOTO_PREVIOUS", "photos::viewer_previous"),
    ("PHOTO_KIND_PHOTO", "photos::kind_photo"),
    ("PHOTO_KIND_SCAN", "photos::kind_scan"),
    ("PHOTO_KIND_VIDEO", "photos::kind_video"),
    ("PLAY", "kit_play"),
    ("PREVIOUS", "kit_previous"),
    ("RETRY", "kit_retry"),
    ("REMINDERS_LABEL", "home::app_reminders"),
    ("REMINDERS_QUICK_ADD", "reminders::quick_add_title"),
    ("REMOVE_DATE", "kit_remove_date"),
    ("SAVE", "kit_save"),
    ("SEARCH", "kit_search"),
    ("SELECT", "kit_select"),
    ("SELECTION_LIMIT", "selection_limit"),
    ("SHARE", "kit_share"),
    ("AUDIO_POSITION", "audio_position"),
    ("VIDEO_POSITION", "photos::video_position"),
    ("VIEWER_CANT_DRAW", "viewer_cant_draw"),
    ("VIEWER_UNREADABLE", "viewer_unreadable"),
    ("VIEWER_CUT", "viewer_cut"),
    ("SHARE_IN_FAILED_ONE", "share_in_failed_one"),
    ("TODAY", "today"),
    ("TRASH_PURGE", "trash_purge"),
    ("TRASH_RESTORE", "trash_restore"),
    ("UNFLAG", "kit_unflag"),
    ("WHATS_NEXT_INTENT_TITLE", "room::whats_next_intent_title"),
    ("WIDGET_HEALTH", "home::app_health"),
    (
        "WIDGET_HEALTH_DESCRIPTION",
        "room::widget_health_description",
    ),
    ("WIDGET_REMINDERS", "home::app_reminders"),
    (
        "WIDGET_REMINDERS_DESCRIPTION",
        "room::widget_reminders_description",
    ),
    ("WIDGET_MEMBER", "room::widget_member"),
    (
        "WIDGET_MEMBER_DESCRIPTION",
        "room::widget_member_description",
    ),
    ("WIDGET_CHOOSE", "room::widget_choose"),
    ("WIDGET_REFRESH", "kit_refresh"),
    ("WIDGET_SMALL", "widgets::small"),
    ("WIDGET_MEDIUM", "widgets::medium"),
    ("WIDGET_LARGE", "widgets::large"),
    ("WIDGET_CHOOSE_ANOTHER", "room::widget_choose_another"),
    ("WIDGET_OPEN", "room::widget_open"),
    ("WIDGET_EMPTY", "room::widget_empty"),
    ("WIDGET_TODAY", "room::widget_today"),
    ("WIDGET_TODAY_DESCRIPTION", "room::widget_today_description"),
    // THE LAUNCH SCREEN FOR A DAMAGED VAULT (#1191): no core is open, so no Rust screen can carry
    // these words. They are the Backup screen's own sentences, said once.
    ("VAULT_SETTING_UP_TITLE", "backup::vault_setting_up_title"),
    ("VAULT_OPENING_TITLE", "backup::vault_opening_title"),
    ("VAULT_LOADING_LINE", "backup::vault_lives_here"),
    ("VAULT_STILL_WORKING", "backup::vault_still_working"),
    ("VAULT_KEY_MISSING_TITLE", "backup::key_missing_title"),
    ("VAULT_KEY_MISSING_LINE", "backup::key_missing_line"),
    ("VAULT_PARTIAL_DAMAGE", "backup::partial_damage_line"),
    (
        "VAULT_PARTIAL_UNAVAILABLE_TITLE",
        "backup::partial_unavailable_title",
    ),
    (
        "VAULT_PARTIAL_UNAVAILABLE",
        "backup::partial_unavailable_line",
    ),
    ("VAULT_CONTINUE", "backup::continue_to_vault"),
    (
        "VAULT_STORAGE_UNAVAILABLE_TITLE",
        "backup::storage_unavailable_title",
    ),
    (
        "VAULT_STORAGE_UNAVAILABLE_LINE",
        "backup::storage_unavailable_line",
    ),
    ("VAULT_RESTORE_COPY_TITLE", "backup::restore_copy_title"),
    ("VAULT_RESTORE_COPY_LINE", "backup::restore_copy_line"),
    ("VAULT_DAMAGED_TITLE", "backup::backup_status_damaged"),
    ("VAULT_DAMAGED_LINE", "backup::backup_line_damaged"),
    ("VAULT_DAMAGED_SAFE", "backup::backup_detail_damaged"),
    ("VAULT_DAMAGED_RESTORE", "home::restore_first_action"),
];

/// The two templates the kit fills, each with its one slot.
const BACK_TO: (&str, &str) = ("back_to", "parent");
const SEARCH_CORRECTED: (&str, &str) = ("search_corrected", "corrected");
const REMOVE_CHIP: (&str, &str) = ("remove_chip", "label");
const DELETE_ITEM: (&str, &str) = ("delete_item", "label");
const REVEAL: (&str, &str) = ("reveal", "label");
const HIDE: (&str, &str) = ("hide", "label");
const COPY: (&str, &str) = ("copy", "label");
const SET_MOMENT: (&str, &str) = ("set_moment", "label");
const TOGGLE_MARK: (&str, &str) = ("toggle_mark", "label");
const CREATE_EVENT_ON_DAY: (&str, &str) = ("create_event_on_day", "day");
const CREATE_EVENT_AT_TIME: (&str, &str, &str) = ("create_event_at_time", "day", "time");
const MOVING_EVENT: (&str, &[&str]) = ("moving_event", &["title", "day", "from", "to"]);
const PHOTO_COUNTER: (&str, &str, &str, &str) = ("photos", "photo_counter", "index", "count");

/// The words the two shells' `KitWords` carry.
#[derive(Debug, PartialEq, Eq)]
pub struct KitWords {
    /// `(member name, text)` in table order.
    pub constants: Vec<(String, String)>,
    pub back_to: String,
    pub search_corrected: String,
    pub remove_chip: String,
    pub delete_item: String,
    pub reveal: String,
    pub hide: String,
    pub copy: String,
    pub set_moment: String,
    pub toggle_mark: String,
    pub create_event_on_day: String,
    pub create_event_at_time: String,
    pub moving_event: String,
    pub photo_counter: String,
    pub page_of: String,
    pub share_in_failed_many: String,
}

/// Undo a Rust string literal's escapes (the subset a catalogue row uses).
fn unescape_rust(body: &str, key: &str) -> Result<String> {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u') => {
                if chars.next() != Some('{') {
                    bail!("design: {key} carries a malformed \\u escape");
                }
                let mut digits = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(d) if d.is_ascii_hexdigit() => digits.push(d),
                        _ => bail!("design: {key} carries a malformed \\u{{…}} escape"),
                    }
                }
                let Some(decoded) = u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                else {
                    bail!("design: {key} carries a \\u{{{digits}}} that is not a character");
                };
                out.push(decoded);
            }
            Some(other) => {
                bail!("design: {key} carries an escape (\\{other}) this reader does not lower")
            }
            None => bail!("design: {key} ends in a lone backslash"),
        }
    }
    Ok(out)
}

/// A quoted Rust string literal at the start of `text`: its raw body and the
/// rest of the text after the closing quote.
fn literal(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('"')?;
    let mut escaped = false;
    for (at, c) in rest.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some((&rest[..at], &rest[at + 1..]));
        }
    }
    None
}

/// `plain key = ("one", "other");` as `(kind, key, one)`.
fn row(line: &str) -> Option<(&str, &str, &str)> {
    let t = line.trim();
    let kind_end = t.find(char::is_whitespace)?;
    let kind = &t[..kind_end];
    if kind != "plain" && kind != "counted" {
        return None;
    }
    let t = t[kind_end..].trim_start();
    let key_end = t
        .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .unwrap_or(t.len());
    let key = &t[..key_end];
    if key.is_empty() {
        return None;
    }
    let t = t[key_end..].trim_start().strip_prefix('=')?.trim_start();
    let t = t.strip_prefix('(')?.trim_start();
    let (one, t) = literal(t)?;
    let t = t.trim_start().strip_prefix(',')?.trim_start();
    let (_other, t) = literal(t)?;
    let t = t.trim_start().strip_prefix(')')?.trim_start();
    let t = t.strip_prefix(';')?;
    if !t.trim().is_empty() {
        return None;
    }
    Some((kind, key, one))
}

/// Every `plain` row of a catalogue file, by key. `strict` makes a row it
/// cannot parse an error; a file read for one word skips a row split over
/// lines, and that word's lookup fails if it was that row.
pub fn read_catalog(source: &str, strict: bool) -> Result<BTreeMap<String, String>> {
    let mut words = BTreeMap::new();
    let mut inside = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if !inside {
            if trimmed
                .strip_prefix("catalog!")
                .is_some_and(|rest| rest.trim_start().starts_with('{'))
            {
                inside = true;
            }
            continue;
        }
        if trimmed == "}" {
            inside = false;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let Some((kind, key, one)) = row(line) else {
            if !strict {
                continue;
            }
            bail!("design: a catalogue row this reader cannot parse: {trimmed}");
        };
        if kind == "plain" {
            words.insert(key.to_owned(), unescape_rust(one, key)?);
        }
    }
    Ok(words)
}

pub(crate) fn lookup(words: &BTreeMap<String, String>, key: &str, source: &str) -> Result<String> {
    match words.get(key) {
        Some(text) if !text.is_empty() => Ok(text.clone()),
        _ => bail!("design: `{key}` is not a plain entry of {source}"),
    }
}

pub(crate) fn slotted(text: String, slot: &str, key: &str) -> Result<String> {
    if !text.contains(&format!("{{{slot}}}")) {
        bail!("design: `{key}` has no {{{slot}}} slot: {text}");
    }
    Ok(text)
}

/// Resolve the kit's words from the shared catalogue and the others.
pub fn resolve(shared: &str, others: &BTreeMap<String, String>) -> Result<KitWords> {
    let words = read_catalog(shared, true)?;
    let mut tables: BTreeMap<&str, BTreeMap<String, String>> = BTreeMap::new();
    for (module, _) in OTHER_SOURCES {
        let Some(source) = others.get(module) else {
            bail!("design: no catalogue named {module}");
        };
        tables.insert(module, read_catalog(source, false)?);
    }
    let mut constants = Vec::new();
    for (name, key) in CONSTANTS {
        let text = if let Some((module, own)) = key.split_once("::") {
            let Some(table) = tables.get(module) else {
                bail!("design: no catalogue named {module}");
            };
            lookup(table, own, WORDS_SOURCE)?
        } else {
            lookup(&words, key, WORDS_SOURCE)?
        };
        constants.push((name.to_owned(), text));
    }
    let calendar = tables
        .get("calendar")
        .expect("calendar source was checked above");
    let moving_event = lookup(calendar, MOVING_EVENT.0, WORDS_SOURCE)?;
    for slot in MOVING_EVENT.1 {
        if !moving_event.contains(&format!("{{{slot}}}")) {
            bail!(
                "design: `{}` must have a {{{slot}}} slot: {moving_event}",
                MOVING_EVENT.0
            );
        }
    }
    let create_event_at_time = lookup(calendar, CREATE_EVENT_AT_TIME.0, WORDS_SOURCE)?;
    if !create_event_at_time.contains(&format!("{{{}}}", CREATE_EVENT_AT_TIME.1))
        || !create_event_at_time.contains(&format!("{{{}}}", CREATE_EVENT_AT_TIME.2))
    {
        bail!(
            "design: `{}` must have both {{{}}} and {{{}}} slots: {create_event_at_time}",
            CREATE_EVENT_AT_TIME.0,
            CREATE_EVENT_AT_TIME.1,
            CREATE_EVENT_AT_TIME.2
        );
    }
    let photos = tables
        .get(PHOTO_COUNTER.0)
        .expect("photos source was checked above");
    let photo_counter = lookup(photos, PHOTO_COUNTER.1, WORDS_SOURCE)?;
    if !photo_counter.contains(&format!("{{{}}}", PHOTO_COUNTER.2))
        || !photo_counter.contains(&format!("{{{}}}", PHOTO_COUNTER.3))
    {
        bail!(
            "design: `photo_counter` must have both {{{}}} and {{{}}} slots: {photo_counter}",
            PHOTO_COUNTER.2,
            PHOTO_COUNTER.3
        );
    }
    let page_of = lookup(&words, "page_of", WORDS_SOURCE)?;
    if !page_of.contains("{n}") || !page_of.contains("{m}") {
        bail!("design: `page_of` must have both {{n}} and {{m}} slots: {page_of}");
    }
    let share_in_failed_many = slotted(
        lookup(&words, "share_in_failed_many", WORDS_SOURCE)?,
        "n",
        "share_in_failed_many",
    )?;
    Ok(KitWords {
        constants,
        back_to: slotted(
            lookup(&words, BACK_TO.0, WORDS_SOURCE)?,
            BACK_TO.1,
            BACK_TO.0,
        )?,
        search_corrected: slotted(
            lookup(&words, SEARCH_CORRECTED.0, WORDS_SOURCE)?,
            SEARCH_CORRECTED.1,
            SEARCH_CORRECTED.0,
        )?,
        remove_chip: slotted(
            lookup(&words, REMOVE_CHIP.0, WORDS_SOURCE)?,
            REMOVE_CHIP.1,
            REMOVE_CHIP.0,
        )?,
        delete_item: slotted(
            lookup(&words, DELETE_ITEM.0, WORDS_SOURCE)?,
            DELETE_ITEM.1,
            DELETE_ITEM.0,
        )?,
        reveal: slotted(lookup(&words, REVEAL.0, WORDS_SOURCE)?, REVEAL.1, REVEAL.0)?,
        hide: slotted(lookup(&words, HIDE.0, WORDS_SOURCE)?, HIDE.1, HIDE.0)?,
        copy: slotted(lookup(&words, COPY.0, WORDS_SOURCE)?, COPY.1, COPY.0)?,
        set_moment: slotted(
            lookup(&words, SET_MOMENT.0, WORDS_SOURCE)?,
            SET_MOMENT.1,
            SET_MOMENT.0,
        )?,
        toggle_mark: slotted(
            lookup(&words, TOGGLE_MARK.0, WORDS_SOURCE)?,
            TOGGLE_MARK.1,
            TOGGLE_MARK.0,
        )?,
        create_event_on_day: slotted(
            lookup(calendar, CREATE_EVENT_ON_DAY.0, WORDS_SOURCE)?,
            CREATE_EVENT_ON_DAY.1,
            CREATE_EVENT_ON_DAY.0,
        )?,
        create_event_at_time,
        moving_event,
        photo_counter,
        page_of,
        share_in_failed_many,
    })
}

/// The Swift and Kotlin string quoting of a word.
pub(crate) fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Kotlin also interpolates `$`.
pub(crate) fn kotlin_quote(value: &str) -> String {
    quote(value).replace('$', "\\$")
}

fn header() -> Vec<String> {
    [
        format!("// GENERATED by `cargo xtask design` from `{WORDS_SOURCE}`."),
        "// Do not edit: change the Rust catalogue.".to_owned(),
        "//".to_owned(),
        "// The words the native kit draws with no view to carry them (#1135). Every".to_owned(),
        "// kit view takes each word as a parameter defaulting to these, so a screen".to_owned(),
        "// whose view carries its own word passes it. The gate's `design` step".to_owned(),
        "// regenerates this file and fails on any difference.".to_owned(),
        String::new(),
    ]
    .to_vec()
}

/// `Words.kt`.
#[must_use]
pub fn kotlin(words: &KitWords) -> String {
    let mut lines = header();
    lines.extend([
        "package org.centraid.design".to_owned(),
        String::new(),
        "public object KitWords {".to_owned(),
    ]);
    for (name, text) in &words.constants {
        lines.push(format!(
            "    public const val {name}: String = {}",
            kotlin_quote(text)
        ));
    }
    lines.extend([
        String::new(),
        "    /** A pushed page's back control, spoken: \"Back to People\"; \"Back\" with no parent. */"
            .to_owned(),
        "    public fun backTo(parent: String): String =".to_owned(),
        format!(
            "        if (parent.isBlank()) BACK else {}.replace(\"{{parent}}\", parent)",
            kotlin_quote(&words.back_to)
        ),
        String::new(),
        "    /** The line under a search field when the core corrected a typo; [corrected] is `SearchField.corrected`. */"
            .to_owned(),
        "    public fun searchCorrected(corrected: String): String =".to_owned(),
        format!(
            "        {}.replace(\"{{corrected}}\", corrected)",
            kotlin_quote(&words.search_corrected)
        ),
        String::new(),
        "    public fun removeChip(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.remove_chip)),
        String::new(),
        "    public fun deleteItem(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.delete_item)),
        String::new(),
        "    public fun reveal(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.reveal)),
        String::new(),
        "    public fun hide(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.hide)),
        String::new(),
        "    public fun copy(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.copy)),
        String::new(),
        "    public fun setMoment(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.set_moment)),
        String::new(),
        "    public fun toggleMark(label: String): String =".to_owned(),
        format!("        {}.replace(\"{{label}}\", label)", kotlin_quote(&words.toggle_mark)),
        String::new(),
        "    public fun createCalendarEvent(day: String): String =".to_owned(),
        format!("        {}.replace(\"{{day}}\", day)", kotlin_quote(&words.create_event_on_day)),
        String::new(),
        "    public fun createCalendarEventAt(day: String, time: String): String =".to_owned(),
        format!("        {}.replace(\"{{day}}\", day).replace(\"{{time}}\", time)", kotlin_quote(&words.create_event_at_time)),
        String::new(),
        "    public fun movingEvent(title: String, day: String, from: String, to: String): String =".to_owned(),
        format!("        {}.replace(\"{{day}}\", day).replace(\"{{from}}\", from).replace(\"{{to}}\", to).replace(\"{{title}}\", title)", kotlin_quote(&words.moving_event)),
        String::new(),
        "    public fun photoCounter(index: String, count: String): String =".to_owned(),
        format!("        {}.replace(\"{{index}}\", index).replace(\"{{count}}\", count)", kotlin_quote(&words.photo_counter)),
        String::new(),
        "    public fun pageOf(n: String, m: String): String =".to_owned(),
        format!("        {}.replace(\"{{n}}\", n).replace(\"{{m}}\", m)", kotlin_quote(&words.page_of)),
        String::new(),
        "    public fun shareInFailed(count: Int): String =".to_owned(),
        format!("        if (count == 1) SHARE_IN_FAILED_ONE else {}.replace(\"{{n}}\", count.toString())", kotlin_quote(&words.share_in_failed_many)),
        "}".to_owned(),
        String::new(),
    ]);
    lines.join("\n")
}

/// Android manifest and AppWidget metadata are parsed before Kotlin runs, so
/// their labels and descriptions are emitted as XML resources from Rust copy.
#[must_use]
pub fn android_xml(words: &KitWords) -> String {
    const RESOURCES: [(&str, &str); 10] = [
        ("widget_member", "WIDGET_MEMBER"),
        ("widget_member_description", "WIDGET_MEMBER_DESCRIPTION"),
        ("widget_choose", "WIDGET_CHOOSE"),
        ("widget_open", "WIDGET_OPEN"),
        ("widget_today", "WIDGET_TODAY"),
        ("widget_today_description", "WIDGET_TODAY_DESCRIPTION"),
        ("widget_reminders", "WIDGET_REMINDERS"),
        (
            "widget_reminders_description",
            "WIDGET_REMINDERS_DESCRIPTION",
        ),
        ("widget_health", "WIDGET_HEALTH"),
        ("widget_health_description", "WIDGET_HEALTH_DESCRIPTION"),
    ];
    let mut lines = vec![
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>".to_owned(),
        "<!-- GENERATED by `cargo xtask design` from the Rust string catalogues. -->".to_owned(),
        "<resources>".to_owned(),
    ];
    for (resource, constant) in RESOURCES {
        let value = words
            .constants
            .iter()
            .find_map(|(name, value)| (name == constant).then_some(value))
            .expect("widget XML word is in the generated constant set");
        lines.push(format!(
            "    <string name=\"{resource}\">{}</string>",
            xml_escape(value)
        ));
    }
    lines.push("</resources>".to_owned());
    lines.push(String::new());
    lines.join("\n")
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "\\'")
}

/// `Words.swift`.
#[must_use]
pub fn swift(words: &KitWords) -> String {
    let mut lines = header();
    lines.extend([
        "import Foundation".to_owned(),
        String::new(),
        "public enum KitWords {".to_owned(),
    ]);
    for (name, text) in &words.constants {
        if name != "WHATS_NEXT_INTENT_TITLE" {
            lines.push(format!("    public static let {name} = {}", quote(text)));
        }
    }
    lines.extend([
        String::new(),
        "    /// A pushed page's back control, spoken: \"Back to People\"; \"Back\" with no parent."
            .to_owned(),
        "    public static func backTo(parent: String) -> String {".to_owned(),
        "        parent.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty".to_owned(),
        format!(
            "            ? BACK : {}.replacingOccurrences(of: \"{{parent}}\", with: parent)",
            quote(&words.back_to)
        ),
        "    }".to_owned(),
        String::new(),
        "    /// The line under a search field when the core corrected a typo; `corrected` is `SearchField.corrected`."
            .to_owned(),
        "    public static func searchCorrected(corrected: String) -> String {".to_owned(),
        format!(
            "        {}.replacingOccurrences(of: \"{{corrected}}\", with: corrected)",
            quote(&words.search_corrected)
        ),
        "    }".to_owned(),
        String::new(),
        "    public static func removeChip(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.remove_chip)),
        "    }".to_owned(),
        String::new(),
        "    public static func deleteItem(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.delete_item)),
        "    }".to_owned(),
        String::new(),
        "    public static func reveal(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.reveal)),
        "    }".to_owned(),
        String::new(),
        "    public static func hide(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.hide)),
        "    }".to_owned(),
        String::new(),
        "    public static func copy(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.copy)),
        "    }".to_owned(),
        String::new(),
        "    public static func setMoment(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.set_moment)),
        "    }".to_owned(),
        String::new(),
        "    public static func toggleMark(label: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{label}}\", with: label)", quote(&words.toggle_mark)),
        "    }".to_owned(),
        String::new(),
        "    public static func createCalendarEvent(day: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{day}}\", with: day)", quote(&words.create_event_on_day)),
        "    }".to_owned(),
        String::new(),
        "    public static func createCalendarEventAt(day: String, time: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{day}}\", with: day).replacingOccurrences(of: \"{{time}}\", with: time)", quote(&words.create_event_at_time)),
        "    }".to_owned(),
        String::new(),
        "    public static func movingEvent(title: String, day: String, from: String, to: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{day}}\", with: day).replacingOccurrences(of: \"{{from}}\", with: from).replacingOccurrences(of: \"{{to}}\", with: to).replacingOccurrences(of: \"{{title}}\", with: title)", quote(&words.moving_event)),
        "    }".to_owned(),
        String::new(),
        "    public static func photoCounter(index: String, count: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{index}}\", with: index).replacingOccurrences(of: \"{{count}}\", with: count)", quote(&words.photo_counter)),
        "    }".to_owned(),
        String::new(),
        "    public static func pageOf(n: String, m: String) -> String {".to_owned(),
        format!("        {}.replacingOccurrences(of: \"{{n}}\", with: n).replacingOccurrences(of: \"{{m}}\", with: m)", quote(&words.page_of)),
        "    }".to_owned(),
        String::new(),
        "    public static func shareInFailed(count: Int) -> String {".to_owned(),
        format!("        count == 1 ? SHARE_IN_FAILED_ONE : {}.replacingOccurrences(of: \"{{n}}\", with: String(count))", quote(&words.share_in_failed_many)),
        "    }".to_owned(),
        "}".to_owned(),
        String::new(),
    ]);
    lines.join("\n")
}

/// `WhatsNextIntentMetadata.swift`. App Intents metadata extraction requires
/// the title literal at the declaration site; referencing a generated static
/// word alias is not accepted by the SDK.
#[must_use]
pub fn whats_next_intent_swift(words: &KitWords) -> String {
    let title = words
        .constants
        .iter()
        .find_map(|(name, value)| (name == "WHATS_NEXT_INTENT_TITLE").then_some(value))
        .expect("the intent title is in the resolved Rust catalogue");
    [
        "// GENERATED by `cargo xtask design` from `crates/screens/src/strings/room.rs`."
            .to_owned(),
        "// Do not edit: change the Rust catalogue.".to_owned(),
        "import AppIntents".to_owned(),
        "import Foundation".to_owned(),
        String::new(),
        "struct WhatsNextIntent: AppIntent {".to_owned(),
        format!(
            "    static let title: LocalizedStringResource = {}",
            quote(title)
        ),
        "    static let openAppWhenRun: Bool = false".to_owned(),
        "    init() {}".to_owned(),
        "}".to_owned(),
        String::new(),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn others(home: &str) -> BTreeMap<String, String> {
        // THE BACKUP CATALOGUE carries every word the constants read from it.
        let mut backup = String::from("catalog! {\n");
        for (_, key) in CONSTANTS {
            if let Some(key) = key.strip_prefix("backup::") {
                backup.push_str(&format!("    plain {key} = (\"w\", \"w\");\n"));
            }
        }
        backup.push_str("}\n");
        BTreeMap::from([
            ("home".to_owned(), home.to_owned()),
            ("backup".to_owned(), backup),
            (
                "notes".to_owned(),
                include_str!("../../screens/src/strings/notes.rs").to_owned(),
            ),
            (
                "health".to_owned(),
                include_str!("../../screens/src/strings/health.rs").to_owned(),
            ),
            (
                "calendar".to_owned(),
                include_str!("../../screens/src/strings/calendar.rs").to_owned(),
            ),
            (
                "docs".to_owned(),
                include_str!("../../screens/src/strings/docs.rs").to_owned(),
            ),
            (
                "follow".to_owned(),
                include_str!("../../screens/src/strings/follow.rs").to_owned(),
            ),
            (
                "photos".to_owned(),
                include_str!("../../screens/src/strings/photos.rs").to_owned(),
            ),
            (
                "reminders".to_owned(),
                include_str!("../../screens/src/strings/reminders.rs").to_owned(),
            ),
            (
                "room".to_owned(),
                include_str!("../../screens/src/strings/room.rs").to_owned(),
            ),
            (
                "widgets".to_owned(),
                include_str!("../../screens/src/strings/widgets.rs").to_owned(),
            ),
        ])
    }

    #[test]
    fn a_row_with_escapes_and_unicode_reads_back_as_its_text() {
        let source = "catalog! {\n    // a comment\n\n    plain a = (\"Quote \\\" and \\u{201c}\", \"x\");\n    counted n = (\"one\", \"many\");\n}\n";
        let words = read_catalog(source, true).expect("reads");
        assert_eq!(
            words.get("a").map(String::as_str),
            Some("Quote \" and \u{201c}")
        );
        assert!(!words.contains_key("n"), "only plain rows are words");
    }

    #[test]
    fn an_unparseable_row_is_an_error_when_strict_and_skipped_when_not() {
        let source = "catalog! {\n    plain a = (\"x\",\n        \"y\");\n}\n";
        assert!(read_catalog(source, true).is_err());
        assert!(read_catalog(source, false).expect("skips").is_empty());
    }

    #[test]
    fn an_unknown_escape_is_an_error() {
        let source = "catalog! {\n    plain a = (\"bad \\q\", \"x\");\n}\n";
        let error = read_catalog(source, true).expect_err("refused");
        assert!(error.to_string().contains("escape"), "{error}");
    }

    #[test]
    fn a_word_the_catalogue_lacks_is_named() {
        let shared = include_str!("../../screens/src/strings/shared.rs")
            .lines()
            .filter(|line| !line.trim_start().starts_with("plain all_day ="))
            .collect::<Vec<_>>()
            .join("\n");
        let error = resolve(
            &shared,
            &others(include_str!("../../screens/src/strings/home.rs")),
        )
        .expect_err("refused");
        assert!(error.to_string().contains("`all_day`"), "{error}");
    }

    #[test]
    fn a_template_without_its_slot_is_refused() {
        let mut shared = String::from("catalog! {\n");
        for (_, key) in CONSTANTS {
            if !key.contains("::") {
                shared.push_str(&format!("    plain {key} = (\"w\", \"w\");\n"));
            }
        }
        shared.push_str("    plain back_to = (\"Back\", \"Back\");\n");
        shared.push_str("    plain search_corrected = (\"{corrected}\", \"{corrected}\");\n}\n");
        shared = shared.replace("}\n", "    plain page_of = (\"Page {n} of {m}\", \"Page {n} of {m}\");\n    plain share_in_failed_many = (\"{n} shared items\", \"{n} shared items\");\n    plain remove_chip = (\"Remove {label}\", \"Remove {label}\");\n    plain delete_item = (\"Delete {label}\", \"Delete {label}\");\n    plain reveal = (\"Reveal {label}\", \"Reveal {label}\");\n    plain hide = (\"Hide {label}\", \"Hide {label}\");\n    plain copy = (\"Copy {label}\", \"Copy {label}\");\n    plain set_moment = (\"Set {label}\", \"Set {label}\");\n    plain toggle_mark = (\"Toggle {label}\", \"Toggle {label}\");\n}\n");
        let home = include_str!("../../screens/src/strings/home.rs");
        let error = resolve(&shared, &others(home)).expect_err("no {parent}");
        assert!(error.to_string().contains("{parent}"), "{error}");
    }

    #[test]
    fn calendar_event_accessibility_templates_require_day_and_time_slots() {
        let home = include_str!("../../screens/src/strings/home.rs").to_owned();
        let mut others = others(&home);
        let calendar = others.get_mut("calendar").expect("calendar catalogue");
        *calendar = calendar.replace(" at {time}", " at");
        let shared = include_str!("../../screens/src/strings/shared.rs");
        let error = resolve(shared, &others).expect_err("missing time slot is refused");
        assert!(error.to_string().contains("{time}"), "{error}");
    }

    #[test]
    fn android_widget_xml_uses_catalogue_words_and_escapes_resources() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| std::fs::read_to_string(root.join(file)).expect("reads");
        let others: BTreeMap<String, String> = OTHER_SOURCES
            .iter()
            .map(|(module, file)| ((*module).to_owned(), read(file)))
            .collect();
        let words = resolve(&read(WORDS_SOURCE), &others).expect("resolves");
        let xml = android_xml(&words);
        assert!(xml.contains("<string name=\"widget_today\">Today</string>"));
        assert!(xml.contains(
            "<string name=\"widget_today_description\">Today’s events and reminders.</string>"
        ));
        assert_eq!(
            xml_escape("A & B < C > D 'E' \"F\""),
            "A &amp; B &lt; C &gt; D \\'E\\' \"F\""
        );
    }

    #[test]
    fn the_committed_catalogue_resolves_every_member() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| std::fs::read_to_string(root.join(file)).expect("reads");
        let others: BTreeMap<String, String> = OTHER_SOURCES
            .iter()
            .map(|(module, file)| ((*module).to_owned(), read(file)))
            .collect();
        let words = resolve(&read(WORDS_SOURCE), &others).expect("resolves");
        assert_eq!(words.constants.len(), CONSTANTS.len());
        assert!(words.back_to.contains("{parent}"));
        assert!(words.remove_chip.contains("{label}"));
        assert!(words.delete_item.contains("{label}"));
        assert!(words.reveal.contains("{label}"));
        assert!(words.hide.contains("{label}"));
        assert!(words.copy.contains("{label}"));
        assert!(words.set_moment.contains("{label}"));
        assert!(words.toggle_mark.contains("{label}"));
        assert!(words.create_event_on_day.contains("{day}"));
        assert!(words.create_event_at_time.contains("{day}"));
        assert!(words.create_event_at_time.contains("{time}"));
        assert!(words.photo_counter.contains("{index}"));
        assert!(words.photo_counter.contains("{count}"));
        assert!(words.page_of.contains("{n}"));
        assert!(words.page_of.contains("{m}"));
        assert!(
            words
                .constants
                .iter()
                .any(|(key, _)| key == "SHARE_IN_FAILED_ONE")
        );
        assert!(words.share_in_failed_many.contains("{n}"));
        assert!(kotlin(&words).contains("shareInFailed(count: Int)"));
        assert!(swift(&words).contains("shareInFailed(count: Int)"));
        assert!(swift(&words).contains("createCalendarEventAt(day: String, time: String)"));
        assert!(kotlin(&words).contains("createCalendarEventAt(day: String, time: String)"));
        assert!(swift(&words).contains("photoCounter(index: String, count: String)"));
        assert!(kotlin(&words).contains("photoCounter(index: String, count: String)"));
        let intent = whats_next_intent_swift(&words);
        assert!(intent.contains("static let title: LocalizedStringResource = \"What’s next\""));
        assert!(intent.contains("struct WhatsNextIntent: AppIntent {"));
        assert!(intent.contains("static let openAppWhenRun: Bool = false"));
        assert!(intent.contains("    init() {}"));
        assert!(!swift(&words).contains("WHATS_NEXT_INTENT_TITLE"));
        assert!(words.constants.contains(&(
            "FIRST_OPEN_HEALTH_CONNECT".to_owned(),
            "Steps, sleep and workouts, read from Health Connect.".to_owned()
        )));
        assert!(words.constants.contains(&(
            "HEALTH_CONNECT_RATIONALE_TITLE".to_owned(),
            "Health Connect".to_owned()
        )));
        assert!(words.constants.contains(&(
            "HEALTH_CONNECT_RATIONALE_CONTINUE".to_owned(),
            "Continue".to_owned()
        )));
        assert!(
            words.constants.contains(&(
                "FOLLOW_HEALTH_NOTE".to_owned(),
                "Health copies what you allow into your vault on this phone. Nothing is sent back."
                    .to_owned()
            ))
        );
    }
}
