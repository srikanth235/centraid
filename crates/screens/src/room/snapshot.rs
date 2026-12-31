//! A ROOM AS TEXT: every app lane's proof. Indented blocks with their fields, empty fields left
//! out, every selector shown as `#label`. The selectors a room claims are stable labels (an
//! entity's id, a verb's name), so a snapshot changes only when what a member sees changes.

use std::ffi::OsStr;
use std::fmt::Write as _;

use centraid_api_proto::core_v1 as wire;
use wire::room_block::Kind as B;

struct Out {
    text: String,
}

/// The mark of an element that carries one, under a name the icon scan does not take for a key.
trait Marked {
    fn symbol(&self) -> String;
}

macro_rules! marked {
    ($($ty:ty),*) => {$(impl Marked for $ty {
        fn symbol(&self) -> String {
            self.icon.clone()
        }
    })*};
}

marked!(
    wire::RoomKey,
    wire::RoomTab,
    wire::RoomMenuItem,
    wire::RoomAction,
    wire::RoomGlyph
);

impl Out {
    fn line(&mut self, depth: usize, head: &str, parts: &[(&str, String)]) {
        let mut line = format!("{}{head}", "  ".repeat(depth));
        for (name, value) in parts {
            if value.is_empty() || value == "0" || value == "false" {
                continue;
            }
            if value == "true" {
                let _ = write!(line, " {name}");
            } else if name.is_empty() {
                let _ = write!(line, " {value}");
            } else {
                let _ = write!(line, " {name}={value}");
            }
        }
        self.text.push_str(line.trim_end());
        self.text.push('\n');
    }
}

fn q_highlighted(text: &str, highlights: &[wire::RoomHighlight]) -> String {
    let mut marked = String::new();
    let mut offset = 0;
    for ch in text.chars() {
        if highlights
            .iter()
            .any(|range| range.length > 0 && range.start == offset)
        {
            marked.push('⟦');
        }
        marked.push(ch);
        offset += ch.len_utf16() as u32;
        if highlights
            .iter()
            .any(|range| range.length > 0 && range.start.saturating_add(range.length) == offset)
        {
            marked.push('⟧');
        }
    }
    q(&marked)
}

fn named(name: &str, text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!(" {name}={text:?}")
    }
}

fn q(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{text:?}")
    }
}

fn sel(id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!("#{id}")
    }
}

fn flag(on: bool) -> String {
    on.to_string()
}

fn set(on: bool) -> String {
    if on { "true".to_owned() } else { String::new() }
}

fn num(n: impl ToString) -> String {
    n.to_string()
}

fn lower(name: &str, prefix: &str) -> String {
    name.strip_prefix(prefix)
        .unwrap_or(name)
        .to_ascii_lowercase()
}

fn tone(value: i32) -> String {
    wire::RoomTone::try_from(value)
        .map(|tone| lower(tone.as_str_name(), "ROOM_TONE_"))
        .ok()
        .filter(|name| name != "unspecified" && name != "neutral")
        .unwrap_or_default()
}

/// The room as text.
#[must_use]
pub fn render(room: &wire::Room) -> String {
    let mut out = Out {
        text: String::new(),
    };
    let kind = wire::RoomKind::try_from(room.kind)
        .map(|kind| lower(kind.as_str_name(), "ROOM_KIND_"))
        .unwrap_or_default();
    out.line(
        0,
        &format!("room {kind}"),
        &[("key", q(&room.key)), ("secure", flag(room.secure))],
    );
    if let Some(header) = &room.header {
        header_of(&mut out, header);
    }
    if let Some(band) = &room.band {
        band_of(&mut out, band);
    }
    match &room.state {
        Some(wire::room::State::Loading(_)) => out.line(1, "loading", &[]),
        Some(wire::room::State::Failed(failed)) => out.line(
            1,
            "failed",
            &[
                ("", q(&failed.sentence)),
                ("retry", q(&failed.retry_label)),
                ("", sel(&failed.retry_selector_id)),
            ],
        ),
        Some(wire::room::State::Ready(ready)) => {
            out.line(1, "ready", &[]);
            for block in &ready.blocks {
                block_of(&mut out, 2, block);
            }
        }
        None => out.line(1, "no state", &[]),
    }
    if let Some(status) = &room.status_line {
        out.line(
            1,
            "status",
            &[
                ("", q(&status.sentence)),
                ("action", q(&status.action_label)),
                ("", sel(&status.action_selector_id)),
                ("refused", flag(status.refused)),
            ],
        );
    }
    if let Some(search) = &room.search {
        out.line(
            1,
            "search",
            &[
                ("open", flag(search.open)),
                ("term", q(&search.term)),
                ("placeholder", q(&search.placeholder)),
                ("", sel(&search.selector_id)),
                ("close", sel(&search.close_selector_id)),
            ],
        );
        for row in &search.containers {
            row_of(&mut out, 2, row, "container");
        }
        if let Some(ask) = &search.ask {
            row_of(&mut out, 2, ask, "ask");
        }
    }
    if let Some(selection) = &room.selection {
        out.line(
            1,
            "selection",
            &[
                ("on", flag(selection.on)),
                ("count", num(selection.count)),
                ("done", sel(&selection.done_selector_id)),
            ],
        );
        for item in &selection.actions {
            menu_item_of(&mut out, 2, item);
        }
    }
    if let Some(timer) = &room.timer {
        out.line(
            1,
            "timer",
            &[
                ("", q(&timer.label)),
                ("ends", num(timer.ends_at_ms)),
                ("of", num(timer.total_seconds)),
                ("said", q(&timer.left_a11y)),
                ("ended", sel(&timer.ended_selector_id)),
            ],
        );
        for key in &timer.keys {
            out.line(
                2,
                "key",
                &[
                    ("", sel(&key.selector_id)),
                    ("", q(&key.label)),
                    ("said", q(&key.a11y_label)),
                ],
            );
        }
    }
    if let Some(bar) = &room.float_bar {
        out.line(1, "float_bar", &[("", q(&bar.label))]);
        for action in &bar.before {
            action_of(&mut out, 2, "before", action);
        }
        if let Some(field) = &bar.field {
            field_of(&mut out, 2, field);
        }
        if let Some(colours) = &bar.colours {
            choice_of(&mut out, 2, "colours", colours);
        }
        for action in &bar.keys {
            action_of(&mut out, 2, "key", action);
        }
    }
    if let Some(bar) = &room.action_bar {
        out.line(1, "action_bar", &[("labelled", flag(bar.labelled))]);
        for key in &bar.keys {
            let mark = &key.icon;
            out.line(
                2,
                "key",
                &[
                    ("", sel(&key.selector_id)),
                    ("", q(&key.label)),
                    ("sym", q(mark)),
                    ("destructive", flag(key.destructive)),
                    ("on", flag(key.on)),
                    ("disabled", flag(key.disabled)),
                ],
            );
        }
    }
    if let Some(place) = &room.restore {
        out.line(
            1,
            "restore",
            &[
                ("anchor", sel(&place.anchor_selector_id)),
                ("fraction", num(place.anchor_fraction_milli)),
                ("term", q(&place.search_term)),
                (
                    "filters",
                    place
                        .filter_selector_ids
                        .iter()
                        .map(|id| sel(id))
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                ("lens", q(&place.lens)),
            ],
        );
    }
    out.text
}

fn header_of(out: &mut Out, header: &wire::RoomHeader) {
    out.line(
        1,
        "header",
        &[
            ("title", q(&header.title)),
            ("subtitle", q(&header.subtitle)),
            ("clear", sel(&header.subtitle_clear_selector_id)),
        ],
    );
    if let Some(back) = &header.back {
        out.line(
            2,
            "back",
            &[("", q(&back.label)), ("", sel(&back.selector_id))],
        );
    }
    if let Some(lead) = &header.lead {
        out.line(
            2,
            "lead",
            &[
                ("", q(&lead.label)),
                ("sym", q(&lead.symbol())),
                ("say", q(&lead.a11y_label)),
                ("", sel(&lead.selector_id)),
            ],
        );
    }
    if let Some(lockup) = &header.lockup {
        let tone = wire::RoomTone::try_from(lockup.status_tone)
            .map(|tone| lower(tone.as_str_name(), "ROOM_TONE_"))
            .unwrap_or_default();
        out.line(
            2,
            "lockup",
            &[
                ("courtyard", courtyard_of(lockup.courtyard.as_ref())),
                ("said", q(&lockup.courtyard_label)),
                ("open", sel(&lockup.courtyard_selector_id)),
                ("status", q(&lockup.status)),
                ("tone", tone),
                ("verb", q(&lockup.status_verb)),
                ("", sel(&lockup.status_selector_id)),
                ("landed", sel(&lockup.landed_selector_id)),
            ],
        );
    }
    for key in &header.keys {
        let role = wire::RoomKeyRole::try_from(key.role)
            .map(|role| lower(role.as_str_name(), "ROOM_KEY_ROLE_"))
            .unwrap_or_default();
        out.line(
            2,
            &format!("key {role}"),
            &[
                ("sym", q(&key.symbol())),
                ("", q(&key.label)),
                ("", sel(&key.selector_id)),
                ("disabled", flag(!key.enabled)),
            ],
        );
        if let Some(menu) = &key.menu {
            menu_of(out, 3, menu);
        }
    }
    if let Some(filter) = &header.filter {
        let chip = filter.chip.as_ref().map_or("", |chip| chip.label.as_str());
        out.line(
            2,
            "filter",
            &[
                ("filtering", flag(filter.filtering)),
                ("clear", sel(&filter.clear_selector_id)),
                ("chip", q(chip)),
                ("show", q(&filter.show_label)),
            ],
        );
        if let Some(menu) = &filter.menu {
            menu_of(out, 3, menu);
        }
        if let Some(filters) = &filter.filters {
            menu_of(out, 3, filters);
        }
    }
}

fn band_of(out: &mut Out, band: &wire::RoomBand) {
    out.line(
        1,
        "band",
        &[
            ("home", sel(&band.home_selector_id)),
            ("search", sel(&band.search_selector_id)),
            ("more", sel(&band.more_selector_id)),
            ("more_selected", flag(band.more_selected)),
        ],
    );
    for tab in &band.tabs {
        out.line(
            2,
            "tab",
            &[
                ("", q(&tab.label)),
                ("sym", q(&tab.symbol())),
                ("selected", flag(tab.selected)),
                ("", sel(&tab.selector_id)),
            ],
        );
    }
    if let Some(more) = &band.more {
        menu_of(out, 2, more);
    }
}

fn menu_of(out: &mut Out, depth: usize, menu: &wire::RoomMenu) {
    out.line(
        depth,
        "menu",
        &[
            ("title", q(&menu.title)),
            ("sheet", flag(menu.sheet)),
            ("", sel(&menu.selector_id)),
        ],
    );
    for section in &menu.sections {
        out.line(depth + 1, "section", &[("", q(&section.heading))]);
        for item in &section.items {
            menu_item_of(out, depth + 2, item);
        }
    }
}

fn menu_item_of(out: &mut Out, depth: usize, item: &wire::RoomMenuItem) {
    out.line(
        depth,
        "item",
        &[
            ("", q(&item.label)),
            ("secondary", q(&item.secondary)),
            ("sym", q(&item.symbol())),
            ("destructive", flag(item.destructive)),
            ("checked", flag(item.checked)),
            ("disabled", flag(!item.enabled && item.submenu.is_empty())),
            ("chevron", flag(item.chevron)),
            ("opens_filters", flag(item.opens_filters)),
            ("", sel(&item.selector_id)),
        ],
    );
    for sub in &item.submenu {
        menu_item_of(out, depth + 1, sub);
    }
}

fn action_of(out: &mut Out, depth: usize, name: &str, action: &wire::RoomAction) {
    out.line(
        depth,
        name,
        &[
            ("", q(&action.label)),
            ("value", q(&action.value)),
            ("sym", q(&action.symbol())),
            ("destructive", flag(action.destructive)),
            ("primary", set(action.primary)),
            ("disabled", flag(!action.enabled)),
            ("", sel(&action.selector_id)),
        ],
    );
}

fn rooms_of(mask: u32) -> String {
    ['A', 'B', 'C', 'D']
        .iter()
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .map(|(_, letter)| *letter)
        .collect()
}

fn courtyard_of(mark: Option<&wire::CourtyardMark>) -> String {
    let Some(mark) = mark else {
        return String::new();
    };
    let mut parts = Vec::new();
    if mark.lit != 0 {
        parts.push(format!("lit:{}", rooms_of(mark.lit)));
    }
    if mark.half != 0 {
        parts.push(format!("half:{}", rooms_of(mark.half)));
    }
    if mark.coming != 0 {
        parts.push(format!("coming:{}", rooms_of(mark.coming)));
    }
    if mark.bar {
        parts.push(format!(
            "bar:{}",
            rooms_of(mark.room | mark.lit | mark.half | mark.coming)
        ));
    }
    if parts.is_empty() {
        "neutral".to_owned()
    } else {
        parts.join("/")
    }
}

fn chips_of(chips: &[wire::RoomChip]) -> String {
    chips
        .iter()
        .map(|chip| {
            let mut text = q(&chip.label);
            let tone = tone(chip.tone);
            if !tone.is_empty() {
                let _ = write!(text, ":{tone}");
            }
            if !chip.remove_selector_id.is_empty() {
                let _ = write!(text, " x{}", sel(&chip.remove_selector_id));
            }
            if !chip.remove_label.is_empty() {
                let _ = write!(text, " says={}", q(&chip.remove_label));
            }
            if !chip.selector_id.is_empty() {
                let _ = write!(text, " key{}", sel(&chip.selector_id));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn mark_of(mark: Option<&wire::RoomMark>) -> String {
    match mark.and_then(|mark| mark.kind.as_ref()) {
        Some(wire::room_mark::Kind::Glyph(glyph)) => format!(
            "glyph:{}{}",
            glyph.icon,
            if glyph.tinted { "/tinted" } else { "" }
        ),
        Some(wire::room_mark::Kind::Thumb(thumb)) => format!("thumb:{}", thumb.r#ref),
        Some(wire::room_mark::Kind::Dot(dot)) => format!("dot:{}", dot.hue_key),
        Some(wire::room_mark::Kind::Initials(initials)) => format!(
            "initials:{}{}{}{}",
            initials.text,
            if initials.hue_key.is_empty() {
                String::new()
            } else {
                format!("/{}", initials.hue_key)
            },
            if initials.round { "/round" } else { "" },
            if initials.photo.is_empty() {
                ""
            } else {
                "/photo"
            }
        ),
        Some(wire::room_mark::Kind::Check(check)) => {
            let state = wire::RoomCheckState::try_from(check.state)
                .map(|state| lower(state.as_str_name(), "ROOM_CHECK_STATE_"))
                .unwrap_or_default();
            format!("check:{state}{}", sel(&check.selector_id))
        }
        None => String::new(),
    }
}

fn widgets_of(out: &mut Out, depth: usize, board: &wire::RoomWidgets) {
    out.line(depth, "widgets", &[]);
    for row in &board.rows {
        out.line(depth + 1, "row", &[("", q(&row.widget_keys.join(" ")))]);
    }
    for widget in &board.widgets {
        let size = wire::RoomWidgetSize::try_from(widget.size)
            .map(|size| lower(size.as_str_name(), "ROOM_WIDGET_SIZE_"))
            .unwrap_or_default();
        let state = wire::RoomWidgetState::try_from(widget.state)
            .map(|state| lower(state.as_str_name(), "ROOM_WIDGET_STATE_"))
            .unwrap_or_default();
        let glyph = widget.glyph.clone().unwrap_or_default();
        let mark = glyph.icon.clone();
        out.line(
            depth + 1,
            &format!("widget {}", widget.widget_key),
            &[
                ("", q(&widget.name)),
                ("size", size),
                ("tall", flag(widget.tall)),
                ("state", state),
                ("holds", flag(widget.holds)),
                ("app", q(&widget.app_key)),
                ("sym", q(&mark)),
                ("hue", q(&glyph.hue_key)),
                ("count", q(&widget.count_label)),
                ("invite", q(&widget.invite)),
                ("say", q(&widget.a11y_label)),
                ("", sel(&widget.selector_id)),
            ],
        );
        if let Some(settings) = &widget.settings {
            out.line(
                depth + 2,
                "settings",
                &[("", q(&settings.label)), ("", sel(&settings.selector_id))],
            );
        }
        match &widget.face {
            Some(wire::room_widget::Face::Day(day)) => {
                out.line(
                    depth + 2,
                    "day",
                    &[("foot", q(&day.foot)), ("nothing", q(&day.nothing))],
                );
                for event in &day.events {
                    out.line(
                        depth + 3,
                        "event",
                        &[
                            ("", q(&event.title)),
                            ("span", q(&event.span)),
                            ("hue", q(&event.hue_key)),
                        ],
                    );
                }
            }
            Some(wire::room_widget::Face::Checklist(list)) => {
                out.line(depth + 2, "checklist", &[]);
                for title in &list.titles {
                    out.line(depth + 3, "item", &[("", q(title))]);
                }
            }
            Some(wire::room_widget::Face::Mosaic(mosaic)) => {
                out.line(
                    depth + 2,
                    "mosaic",
                    &[
                        ("caption", q(&mosaic.caption)),
                        ("absent", q(&mosaic.absent_line)),
                    ],
                );
                for thumb in &mosaic.thumbs {
                    out.line(
                        depth + 3,
                        "thumb",
                        &[("", q(&thumb.r#ref)), ("hue", q(&thumb.hue_key))],
                    );
                }
            }
            Some(wire::room_widget::Face::Glance(glance)) => out.line(
                depth + 2,
                "glance",
                &[("", q(&glance.figure)), ("caption", q(&glance.caption))],
            ),
            Some(wire::room_widget::Face::Line(line)) => out.line(
                depth + 2,
                "line",
                &[("", q(&line.title)), ("meta", q(&line.meta))],
            ),
            None => {}
        }
    }
}

fn photo_tile_kind(kind: i32) -> String {
    wire::RoomPhotoTileKind::try_from(kind)
        .map(|kind| lower(kind.as_str_name(), "ROOM_PHOTO_TILE_KIND_"))
        .unwrap_or_default()
}

fn row_of(out: &mut Out, depth: usize, row: &wire::RoomRow, head: &str) {
    let trailing = if row.trailing.is_empty() {
        String::new()
    } else {
        let tone = tone(row.trailing_tone);
        if tone.is_empty() {
            q(&row.trailing)
        } else {
            format!("{}:{tone}", q(&row.trailing))
        }
    };
    out.line(
        depth,
        head,
        &[
            ("", sel(&row.selector_id)),
            ("", q(&row.title)),
            (
                "snippet",
                q_highlighted(&row.snippet, &row.snippet_highlights),
            ),
            ("meta", q_highlighted(&row.meta, &row.meta_highlights)),
            ("trailing", trailing),
            ("trailing_rest", q(&row.trailing_rest)),
            (
                "bar_bp",
                row.bar_bp.map(|bp| bp.to_string()).unwrap_or_default(),
            ),
            (
                "toggle",
                row.toggle
                    .as_ref()
                    .map(|toggle| if toggle.on { "on" } else { "off" }.to_owned())
                    .unwrap_or_default(),
            ),
            ("chips", chips_of(&row.chips)),
            ("mark", mark_of(row.mark.as_ref())),
            ("a11y", q(&row.a11y_label)),
            ("dimmed", flag(row.dimmed)),
            ("chevron", flag(row.chevron)),
            ("starred", flag(row.starred)),
            ("chips_inline", flag(row.chips_inline)),
            ("picking", flag(row.picking)),
            ("meta_accent", q(&row.meta_accent)),
            ("menu_key", flag(row.menu_key)),
            (
                "remove",
                if row.remove_selector_id.is_empty() {
                    String::new()
                } else {
                    format!("{} {}", q(&row.remove_label), sel(&row.remove_selector_id))
                },
            ),
            (
                "link",
                if row.link_selector_id.is_empty() {
                    String::new()
                } else {
                    format!("{} {}", q(&row.link_label), sel(&row.link_selector_id))
                },
            ),
            ("pending", flag(row.pending)),
            ("selected", flag(row.selected)),
            ("grip", flag(row.move_grip)),
            (
                "swipe",
                row.swipe
                    .as_ref()
                    .map(|swipe| format!("{} {}", q(&swipe.label), sel(&swipe.selector_id)))
                    .unwrap_or_default(),
            ),
        ],
    );
    if let Some(menu) = &row.menu {
        menu_of(out, depth + 1, menu);
    }
}

fn widget_of(
    out: &mut Out,
    depth: usize,
    kind: &str,
    card: &wire::MemberWidgetCard,
    selector: String,
) {
    let button = card.button.as_ref().map(|button| q(&button.text));
    out.line(
        depth,
        kind,
        &[
            ("", q(&card.spoken)),
            ("ground", q(&card.ground)),
            ("button", button.unwrap_or_default()),
            ("", selector),
        ],
    );
}

fn chat_reply_of(out: &mut Out, depth: usize, reply: &wire::RoomChatReply) {
    if let Some(lead) = &reply.lead {
        out.line(depth, "lead", &[]);
        spans_of(out, depth + 1, &lead.spans);
    }
    if let Some(face) = &reply.face {
        out.line(depth, "face", &[("", q(&face.text))]);
    }
    if let Some(graph) = &reply.graph {
        out.line(
            depth,
            "graph",
            &[
                ("ground", q(&graph.ground)),
                ("figure", q(&graph.figure)),
                ("caption", q(&graph.caption)),
                ("average", num(graph.average_milli)),
                ("a11y", q(&graph.a11y_label)),
            ],
        );
        for bar in &graph.bars {
            out.line(
                depth + 1,
                "bar",
                &[
                    ("", q(&bar.label)),
                    ("height", num(bar.height_milli)),
                    ("absent", flag(bar.absent)),
                    ("bright", flag(bar.bright)),
                ],
            );
        }
        for (name, action) in [("earlier", &graph.earlier), ("later", &graph.later)] {
            if let Some(action) = action {
                action_of(out, depth + 1, name, action);
            }
        }
        for span in &graph.spans {
            action_of(out, depth + 1, "span", span);
        }
    }
    for row in &reply.rows {
        row_of(out, depth, row, "row");
    }
    if let Some(photos) = &reply.photos {
        out.line(depth, "photos", &[]);
        for tile in &photos.tiles {
            out.line(
                depth + 1,
                "tile",
                &[
                    ("kind", photo_tile_kind(tile.kind)),
                    ("", sel(&tile.selector_id)),
                    ("a11y", q(&tile.a11y_label)),
                ],
            );
        }
        if let Some(more) = &photos.more {
            action_of(out, depth + 1, "more", more);
        }
    }
    for face in &reply.faces {
        out.line(
            depth,
            "face",
            &[
                ("", q(&face.name)),
                ("detail", q(&face.detail)),
                ("", sel(&face.selector_id)),
            ],
        );
    }
    for (name, action) in [("more", &reply.more), ("add", &reply.add)] {
        if let Some(action) = action {
            action_of(out, depth, name, action);
        }
    }
    if let Some(source) = &reply.source {
        out.line(
            depth,
            "source",
            &[
                ("", q(&source.text)),
                ("app", q(&source.app_key)),
                ("", sel(&source.selector_id)),
            ],
        );
    }
    for button in &reply.buttons {
        action_of(out, depth, "button", button);
    }
    if !reply.note.is_empty() {
        out.line(depth, "note", &[("", q(&reply.note))]);
    }
}

fn chat_change_of(out: &mut Out, depth: usize, change: &wire::RoomChatChange) {
    out.line(depth, "change", &[("remaining", q(&change.remaining))]);
    for row in &change.rows {
        out.line(
            depth + 1,
            "row",
            &[
                ("", q(&row.title)),
                ("mark", mark_of(row.mark.as_ref())),
                ("before", q(&row.before)),
                ("after", q(&row.after)),
                ("details", q(&row.details.join(" | "))),
                ("left_out", flag(row.left_out)),
                ("a11y", q(&row.a11y_label)),
                ("", sel(&row.selector_id)),
            ],
        );
    }
    for field in &change.fields {
        let mark = field.icon.clone();
        out.line(
            depth + 1,
            "field",
            &[
                ("", q(&field.label)),
                ("a11y", q(&field.a11y_label)),
                ("mark", q(&mark)),
                ("missing", flag(field.missing)),
                ("", sel(&field.selector_id)),
            ],
        );
        if let Some(menu) = &field.menu {
            menu_of(out, depth + 2, menu);
        }
    }
    for (name, action) in [("confirm", &change.confirm), ("dismiss", &change.dismiss)] {
        if let Some(action) = action {
            action_of(out, depth + 1, name, action);
        }
    }
}

fn block_of(out: &mut Out, depth: usize, block: &wire::RoomBlock) {
    let Some(kind) = &block.kind else {
        out.line(depth, "empty block", &[]);
        return;
    };
    match kind {
        B::WidgetPreview(card) => widget_of(out, depth, "widget", card, String::new()),
        B::WidgetGallery(gallery) => {
            out.line(depth, "widgets", &[]);
            for tile in &gallery.tiles {
                if let Some(card) = &tile.card {
                    widget_of(out, depth + 1, "widget", card, sel(&tile.selector_id));
                }
            }
        }
        B::Setup(setup) => {
            out.line(
                depth,
                "setup",
                &[
                    ("", q(&setup.title)),
                    ("body", q(&setup.body)),
                    ("progress", q(&setup.progress)),
                    ("", sel(&setup.selector_id)),
                ],
            );
        }
        B::Hero(hero) => {
            out.line(
                depth,
                "hero",
                &[
                    ("", q(&hero.title)),
                    ("noun", q(&hero.noun)),
                    ("mark", mark_of(hero.mark.as_ref())),
                    ("chips", chips_of(&hero.chips)),
                    ("leading", set(hero.leading)),
                    ("starred", q(&hero.starred)),
                ],
            );
            for line in &hero.lines {
                out.line(depth + 1, "line", &[("", q(line))]);
            }
            if let Some(menu) = &hero.mark_menu {
                menu_of(out, depth + 1, menu);
            }
            if let Some(primary) = &hero.primary {
                action_of(out, depth + 1, "primary", primary);
            }
        }
        B::Section(section) => {
            out.line(
                depth,
                "section",
                &[
                    ("", sel(&section.selector_id)),
                    ("", q(&section.heading)),
                    ("count", q(&section.count_label)),
                    ("next", sel(&section.next_page_selector_id)),
                    ("next_failed", q(&section.next_page_failed)),
                    ("rail", flag(section.rail)),
                    ("ruled", set(section.ruled)),
                    (
                        "style",
                        wire::RoomSectionStyle::try_from(section.style)
                            .ok()
                            .filter(|style| *style != wire::RoomSectionStyle::Unspecified)
                            .map(|style| lower(style.as_str_name(), "ROOM_SECTION_STYLE_"))
                            .unwrap_or_default(),
                    ),
                ],
            );
            if let Some(trailing) = &section.trailing {
                action_of(out, depth + 1, "trailing", trailing);
            }
            if let Some(menu) = &section.menu {
                menu_of(out, depth + 1, menu);
            }
            for inner in &section.blocks {
                block_of(out, depth + 1, inner);
            }
        }
        B::Row(row) => row_of(out, depth, row, "row"),
        B::Facts(facts) => {
            out.line(depth, "facts", &[("inline", flag(facts.inline))]);
            for fact in &facts.facts {
                let kind = wire::RoomFactKind::try_from(fact.kind)
                    .map(|kind| lower(kind.as_str_name(), "ROOM_FACT_KIND_"))
                    .unwrap_or_default();
                out.line(
                    depth + 1,
                    "fact",
                    &[
                        ("", q(&fact.label)),
                        ("", q(&fact.value)),
                        ("kind", kind),
                        ("sealed", flag(fact.sealed)),
                        ("note", q(&fact.note)),
                        ("open", sel(&fact.open_selector_id)),
                        ("copy", sel(&fact.copy_selector_id)),
                        ("reveal", sel(&fact.reveal_selector_id)),
                    ],
                );
                for key in &fact.keys {
                    action_of(out, depth + 2, "key", key);
                }
                if let Some(menu) = &fact.menu {
                    menu_of(out, depth + 2, menu);
                }
            }
        }
        B::Form(form) => form_of(out, depth, form),
        B::Choice(choice) => choice_of(out, depth, "choice", choice),
        B::Figure(figure) => {
            out.line(
                depth,
                "figure",
                &[
                    ("", q(&figure.label)),
                    ("", q(&figure.value)),
                    ("caption", q(&figure.caption)),
                    ("tone", tone(figure.tone)),
                    ("trailing", q(&figure.trailing)),
                    ("plan", figure.plan_bp.map(num).unwrap_or_default()),
                    ("pace", figure.pace_bp.map(num).unwrap_or_default()),
                    ("mono", set(figure.mono)),
                    ("bare", set(figure.bare)),
                    ("note", q(&figure.note)),
                    ("chips", chips_of(&figure.chips)),
                    (
                        "note_tone",
                        if figure.note.is_empty() {
                            String::new()
                        } else {
                            tone(figure.note_tone)
                        },
                    ),
                ],
            );
            for part in &figure.value_parts {
                out.line(
                    depth + 1,
                    if part.unit { "unit" } else { "part" },
                    &[("", q(&part.text))],
                );
            }
            for share in &figure.segments {
                out.line(
                    depth + 1,
                    "share",
                    &[("", num(share.share_bp)), ("hue", q(&share.hue_key))],
                );
            }
            for column in &figure.columns {
                out.line(
                    depth + 1,
                    "column",
                    &[
                        ("", q(&column.label)),
                        ("", q(&column.value)),
                        ("tone", tone(column.tone)),
                    ],
                );
            }
        }
        B::Prose(prose) => {
            if !prose.rich.is_empty() {
                out.line(
                    depth,
                    "prose",
                    &[
                        (
                            "mark",
                            prose
                                .mark
                                .as_ref()
                                .map(|mark| mark_of(Some(mark)))
                                .unwrap_or_default(),
                        ),
                        ("", sel(&prose.edit_selector_id)),
                    ],
                );
                rich_of(out, depth + 1, &prose.rich);
                return;
            }
            out.line(
                depth,
                "prose",
                &[
                    ("", q(&prose.text)),
                    (
                        "mark",
                        prose
                            .mark
                            .as_ref()
                            .map(|mark| mark_of(Some(mark)))
                            .unwrap_or_default(),
                    ),
                    ("", sel(&prose.edit_selector_id)),
                    ("small", set(prose.small)),
                ],
            );
            for span in &prose.spans {
                out.line(
                    depth + 1,
                    "link",
                    &[
                        ("", format!("{}..{}", span.start, span.end)),
                        ("", sel(&span.selector_id)),
                    ],
                );
            }
        }
        B::Media(media) => media_of(out, depth, media),
        B::Progress(progress) => {
            out.line(
                depth,
                "progress",
                &[
                    ("", q(&progress.label)),
                    ("done", num(progress.done)),
                    ("total", num(progress.total)),
                    ("count", q(&progress.count_label)),
                    ("courtyard", set(progress.courtyard)),
                ],
            );
            if let Some(cancel) = &progress.cancel {
                action_of(out, depth + 1, "cancel", cancel);
            }
        }
        B::Empty(empty) => {
            out.line(
                depth,
                "empty",
                &[
                    (
                        "glyph",
                        q(&empty
                            .glyph
                            .as_ref()
                            .map(|g| g.icon.clone())
                            .unwrap_or_default()),
                    ),
                    ("", q(&empty.title)),
                    ("body", q(&empty.body)),
                ],
            );
            if let Some(action) = &empty.action {
                action_of(out, depth + 1, "action", action);
            }
            if let Some(also) = &empty.also {
                action_of(out, depth + 1, "also", also);
            }
        }
        B::Wall(wall) => {
            out.line(
                depth,
                "wall",
                &[
                    ("", q(&wall.title)),
                    ("body", q(&wall.body)),
                    ("note", q(&wall.note)),
                    ("failure", q(&wall.failure)),
                    ("asks-now", flag(wall.ask_now)),
                ],
            );
            if let Some(unlock) = &wall.unlock {
                action_of(out, depth + 1, "unlock", unlock);
            }
        }
        B::Tiles(tiles) => {
            out.line(depth, "tiles", &[]);
            for tile in &tiles.tiles {
                out.line(
                    depth + 1,
                    "tile",
                    &[
                        ("", q(&tile.label)),
                        ("subtitle", q(&tile.subtitle)),
                        (
                            "glyph",
                            q(&tile
                                .glyph
                                .as_ref()
                                .map(|g| g.icon.clone())
                                .unwrap_or_default()),
                        ),
                        ("", sel(&tile.selector_id)),
                    ],
                );
            }
        }
        B::Widgets(board) => widgets_of(out, depth, board),
        B::Month(month) => {
            out.line(
                depth,
                "month",
                &[
                    ("", q(&month.title)),
                    ("weekdays", month.weekdays.concat()),
                    ("lead", num(month.lead)),
                ],
            );
            for (name, key) in [("earlier", &month.earlier), ("later", &month.later)] {
                if let Some(key) = key {
                    action_of(out, depth + 1, name, key);
                }
            }
            for day in &month.days {
                let mark = match day.mark() {
                    wire::RoomDayMark::Unspecified => "",
                    wire::RoomDayMark::Filled => "filled",
                    wire::RoomDayMark::Dashed => "dashed",
                };
                out.line(
                    depth + 1,
                    "day",
                    &[
                        ("", q(&day.label)),
                        ("", mark.to_owned()),
                        ("today", set(day.today)),
                        ("said", q(&day.a11y_label)),
                        ("", sel(&day.selector_id)),
                    ],
                );
            }
            for key in &month.legend {
                out.line(depth + 1, "legend", &[("", q(&key.label))]);
            }
        }
        B::Sets(sets) => {
            out.line(depth, "sets", &[("", q(&sets.columns.join(" | ")))]);
            for row in &sets.rows {
                out.line(
                    depth + 1,
                    "set",
                    &[
                        ("", q(&row.label)),
                        ("last", q(&row.last)),
                        ("said", q(&row.last_a11y)),
                        ("ticked", set(row.ticked)),
                        ("tick", q(&row.tick_a11y)),
                        ("", sel(&row.tick_selector_id)),
                    ],
                );
                for field in &row.boxes {
                    field_of(out, depth + 2, field);
                }
            }
        }
        B::HealthMetrics(cards) => {
            out.line(depth, "health_metrics", &[]);
            for card in &cards.metrics {
                let mark = card.icon.clone();
                let spark = card
                    .spark_bp
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                out.line(
                    depth + 1,
                    "metric",
                    &[
                        ("", q(&card.label)),
                        ("when", q(&card.when)),
                        ("value", q(&card.value)),
                        ("unit", q(&card.unit)),
                        ("typical", q(&card.typical)),
                        ("good", flag(card.good)),
                        ("wide", flag(card.wide)),
                        ("spark", spark),
                        ("sym", q(&mark)),
                        ("note", q(&card.note)),
                        (
                            "take",
                            card.take
                                .as_ref()
                                .map(|take| {
                                    format!("{} {}", q(&take.label), sel(&take.selector_id))
                                })
                                .unwrap_or_default(),
                        ),
                        ("", sel(&card.selector_id)),
                    ],
                );
            }
        }
        B::Notice(notice) => {
            out.line(
                depth,
                "notice",
                &[
                    ("", sel(&notice.selector_id)),
                    ("source", q(&notice.source)),
                    ("", q(&notice.title)),
                    ("body", q(&notice.body)),
                ],
            );
        }
        B::Banner(banner) => {
            out.line(
                depth,
                "banner",
                &[
                    ("", q(&banner.title)),
                    ("body", q(&banner.body)),
                    (
                        "warning",
                        set(banner.tone == wire::RoomTone::Warning as i32),
                    ),
                ],
            );
            if let Some(action) = &banner.action {
                action_of(out, depth + 1, "action", action);
            }
        }
        B::Tags(tags) => tags_of(out, depth, tags),
        B::Actions(pills) => {
            out.line(
                depth,
                "actions",
                &[
                    ("stacked", set(pills.stacked)),
                    ("toolbar", set(pills.toolbar)),
                ],
            );
            for action in &pills.actions {
                action_of(out, depth + 1, "pill", action);
            }
        }
        B::DocCards(cards) => {
            out.line(depth, "doc_cards", &[]);
            for card in &cards.cards {
                out.line(
                    depth + 1,
                    "card",
                    &[
                        ("", sel(&card.selector_id)),
                        ("", q(&card.title)),
                        ("meta", q(&card.meta)),
                        ("badge", q(&card.badge)),
                        (
                            "sym",
                            q(&card
                                .glyph
                                .as_ref()
                                .map(|g| g.icon.clone())
                                .unwrap_or_default()),
                        ),
                        ("selected", flag(card.selected)),
                    ],
                );
                if let Some(menu) = &card.menu {
                    menu_of(out, depth + 2, menu);
                }
            }
        }
        B::PhotoShelves(strip) => {
            out.line(depth, "photo_shelves", &[]);
            for shelf in &strip.shelves {
                let cover = shelf
                    .cover
                    .as_ref()
                    .map(|thumb| thumb.r#ref.clone())
                    .unwrap_or_default();
                let mark = shelf
                    .glyph
                    .as_ref()
                    .map(|g| g.icon.clone())
                    .unwrap_or_default();
                out.line(
                    depth + 1,
                    "shelf",
                    &[
                        ("", q(&shelf.title)),
                        ("count", q(&shelf.count_label)),
                        ("cover", q(&cover)),
                        ("sym", q(&mark)),
                        ("", sel(&shelf.selector_id)),
                    ],
                );
            }
        }
        B::Intro(intro) => {
            out.line(
                depth,
                "intro",
                &[("", q(&intro.title)), ("body", q(&intro.body))],
            );
            for point in &intro.points {
                let glyph = point.glyph.clone().unwrap_or_default();
                out.line(
                    depth + 1,
                    "point",
                    &[
                        ("", q(&point.title)),
                        ("body", q(&point.body)),
                        ("sym", q(&glyph.symbol())),
                        ("mark", courtyard_of(glyph.mark.as_ref())),
                    ],
                );
            }
            if let Some(action) = &intro.primary {
                action_of(out, depth + 1, "primary", action);
            }
            if let Some(action) = &intro.secondary {
                action_of(out, depth + 1, "secondary", action);
            }
        }
        B::Trash(trash) => {
            out.line(
                depth,
                "trash",
                &[
                    ("", q(&trash.heading)),
                    ("next", sel(&trash.next_page_selector_id)),
                    ("next_failed", q(&trash.next_page_failed)),
                ],
            );
            for row in &trash.rows {
                out.line(
                    depth + 1,
                    "row",
                    &[
                        ("", sel(&row.selector_id)),
                        ("", q(&row.title)),
                        ("detail", q(&row.detail)),
                        ("meta", q(&row.meta)),
                        ("mark", mark_of(row.mark.as_ref())),
                        ("restore", sel(&row.restore_selector_id)),
                        ("purge", sel(&row.purge_selector_id)),
                    ],
                );
            }
            if let Some(empty) = &trash.empty_trash {
                action_of(out, depth + 1, "empty_trash", empty);
            }
        }
        B::Confirm(confirm) => {
            let class = wire::RoomConfirmClass::try_from(confirm.class)
                .map(|class| lower(class.as_str_name(), "ROOM_CONFIRM_CLASS_"))
                .unwrap_or_default();
            out.line(
                depth,
                &format!("confirm {class}"),
                &[
                    ("", q(&confirm.title)),
                    ("body", q(&confirm.body)),
                    ("warning", q(&confirm.warning)),
                    (
                        "yes",
                        format!(
                            "{}{}",
                            q(&confirm.confirm_label),
                            sel(&confirm.confirm_selector_id)
                        ),
                    ),
                    (
                        "no",
                        format!(
                            "{}{}",
                            q(&confirm.cancel_label),
                            sel(&confirm.cancel_selector_id)
                        ),
                    ),
                ],
            );
        }
        B::Menu(menu) => menu_of(out, depth, menu),
        B::Attachments(attachments) => {
            out.line(depth, "attachments", &[("", q(&attachments.heading))]);
            for row in &attachments.items {
                row_of(out, depth + 1, row, "row");
            }
            if let Some(add) = &attachments.add {
                menu_of(out, depth + 1, add);
            }
        }
        B::Says(says) => {
            let source = wire::RoomSaysSource::try_from(says.source)
                .map(|source| lower(source.as_str_name(), "ROOM_SAYS_SOURCE_"))
                .unwrap_or_default();
            out.line(
                depth,
                &format!("says {source}"),
                &[("", q(&says.heading)), ("take", q(&says.take_label))],
            );
            for field in &says.fields {
                out.line(
                    depth + 1,
                    "field",
                    &[
                        ("", q(&field.label)),
                        ("stated", q(&field.stated)),
                        ("mine", q(&field.mine)),
                        ("", sel(&field.take_selector_id)),
                    ],
                );
            }
        }
        B::EarlierVersions(earlier) => out.line(
            depth,
            "earlier_versions",
            &[
                ("", q(&earlier.summary)),
                ("count", num(earlier.count)),
                ("", sel(&earlier.selector_id)),
            ],
        ),
        B::ChatThread(thread) => {
            out.line(depth, "chat_thread", &[]);
            if let Some(greeting) = &thread.greeting {
                out.line(
                    depth + 1,
                    "greeting",
                    &[("", q(&greeting.title)), ("line", q(&greeting.line))],
                );
            }
            for starter in &thread.starters {
                out.line(
                    depth + 1,
                    "starter",
                    &[
                        ("", q(&starter.title)),
                        ("meta", q(&starter.meta)),
                        ("app", q(&starter.app_key)),
                        ("", sel(&starter.selector_id)),
                    ],
                );
            }
            if let Some(setup) = &thread.setup {
                let phase = wire::RoomChatPhase::try_from(setup.phase)
                    .map(|phase| lower(phase.as_str_name(), "ROOM_CHAT_PHASE_"))
                    .unwrap_or_default();
                out.line(
                    depth + 1,
                    &format!("setup {phase}"),
                    &[
                        ("", q(&setup.title)),
                        ("body", q(&setup.body)),
                        ("size", q(&setup.size_label)),
                    ],
                );
                for action in &setup.actions {
                    out.line(
                        depth + 2,
                        "action",
                        &[("", q(&action.label)), ("", sel(&action.selector_id))],
                    );
                }
            }
            if let Some(banner) = &thread.banner {
                out.line(
                    depth + 1,
                    "banner",
                    &[("", q(&banner.title)), ("meta", q(&banner.meta))],
                );
            }
            for message in &thread.messages {
                out.line(
                    depth + 1,
                    if message.mine { "mine" } else { "answer" },
                    &[
                        ("", q(&message.text)),
                        ("chips", chips_of(&message.chips)),
                        ("streaming", flag(message.streaming)),
                        ("dimmed", flag(message.dimmed)),
                    ],
                );
                if !message.looking.is_empty() {
                    out.line(depth + 2, "looking", &[("", q(&message.looking))]);
                }
                for part in &message.parts {
                    rich_of(out, depth + 2, &part.prose);
                    if !part.code.is_empty() {
                        out.line(depth + 2, "code", &[("", q(&part.code))]);
                    }
                }
                if let Some(reply) = &message.reply {
                    chat_reply_of(out, depth + 2, reply);
                }
                if let Some(ended) = &message.ended {
                    out.line(
                        depth + 2,
                        "ended",
                        &[
                            ("", q(&ended.label)),
                            ("failed", flag(ended.failed)),
                            (
                                "retry",
                                ended
                                    .retry
                                    .as_ref()
                                    .map(|retry| sel(&retry.selector_id))
                                    .unwrap_or_default(),
                            ),
                        ],
                    );
                }
                if let Some(edit) = &message.edit {
                    out.line(
                        depth + 2,
                        "edit",
                        &[
                            (
                                "",
                                q(edit.draft.as_ref().map_or("", |draft| draft.value.as_str())),
                            ),
                            ("", sel(&edit.text_selector_id)),
                        ],
                    );
                }
                if let Some(change) = &message.change {
                    chat_change_of(out, depth + 2, change);
                }
                for action in &message.menu {
                    out.line(
                        depth + 2,
                        "menu",
                        &[("", q(&action.label)), ("", sel(&action.selector_id))],
                    );
                }
                for item in &message.items {
                    out.line(
                        depth + 2,
                        "item",
                        &[
                            ("", q(&item.title)),
                            ("meta", q(&item.meta)),
                            ("app", q(&item.app_key)),
                            ("label", q(&item.app_label)),
                            ("gone", flag(item.gone)),
                            (
                                "secret",
                                item.secret
                                    .as_ref()
                                    .map(|fact| q(&fact.label))
                                    .unwrap_or_default(),
                            ),
                            ("", sel(&item.selector_id)),
                        ],
                    );
                }
            }
            if let Some(composer) = &thread.composer {
                out.line(
                    depth + 1,
                    "composer",
                    &[
                        ("", q(&composer.placeholder)),
                        ("enabled", flag(composer.enabled)),
                        ("error", q(&composer.error)),
                        ("text", sel(&composer.text_selector_id)),
                        ("send", sel(&composer.send_selector_id)),
                        ("attach", sel(&composer.attach_selector_id)),
                    ],
                );
            }
        }
        B::LockerCode(code) => out.line(
            depth,
            "locker_code",
            &[
                ("", q(&code.label)),
                ("code", q(&code.code)),
                ("left", num(code.seconds_left)),
                ("", sel(&code.copy_selector_id)),
                ("refresh", sel(&code.refresh_selector_id)),
            ],
        ),
        B::Origin(origin) => out.line(
            depth,
            "origin",
            &[("", q(&origin.line)), ("", sel(&origin.selector_id))],
        ),
        B::CalendarGrid(grid) => {
            let view = wire::RoomCalendarView::try_from(grid.view)
                .map(|view| lower(view.as_str_name(), "ROOM_CALENDAR_VIEW_"))
                .unwrap_or_default();
            out.line(
                depth,
                &format!("calendar_grid {view}"),
                &[
                    ("anchor", q(&grid.anchor_day)),
                    ("now", num(grid.now_minute)),
                    ("prev", sel(&grid.prev_selector_id)),
                    ("next", sel(&grid.next_selector_id)),
                    ("create", sel(&grid.create_selector_id)),
                    ("weekdays", q(&grid.weekday_header.concat())),
                ],
            );
            if !grid.overdue_label.is_empty() {
                out.line(depth + 1, "overdue", &[("", q(&grid.overdue_label))]);
            }
            for bar in &grid.bars {
                let title = bar.item.as_ref().map_or("", |item| item.title.as_str());
                out.line(
                    depth + 1,
                    "bar",
                    &[
                        ("", q(title)),
                        ("column", num(bar.column)),
                        ("span", num(bar.span)),
                        ("row", num(bar.row)),
                    ],
                );
            }
            for day in &grid.strip {
                out.line(
                    depth + 1,
                    "strip",
                    &[
                        ("", q(&day.day)),
                        (
                            "",
                            q(&format!("{} {}", day.weekday_initial, day.number_label)),
                        ),
                        ("today", flag(day.today)),
                        ("selected", flag(day.selected)),
                        ("dots", q(&day.dot_hue_keys.join(" "))),
                    ],
                );
            }
            for day in &grid.days {
                out.line(
                    depth + 1,
                    "day",
                    &[
                        ("", q(&day.day)),
                        ("label", q(&day.label)),
                        ("number", q(&day.number_label)),
                        ("initial", q(&day.weekday_initial)),
                        ("weekend", flag(day.weekend)),
                        ("month", q(&day.month_label)),
                        ("today", flag(day.today)),
                        ("selected", flag(day.selected)),
                        ("out_of_scope", flag(!day.in_scope)),
                        ("more", num(day.more_count)),
                        ("a11y", q(&day.a11y_label)),
                    ],
                );
                for item in &day.items {
                    let kind = wire::RoomCalendarItemKind::try_from(item.kind)
                        .map(|kind| lower(kind.as_str_name(), "ROOM_CALENDAR_ITEM_KIND_"))
                        .unwrap_or_default();
                    out.line(
                        depth + 2,
                        &format!("item {kind}"),
                        &[
                            ("", sel(&item.selector_id)),
                            ("", q(&item.title)),
                            ("time", q(&item.time_label)),
                            ("detail", q(&item.detail)),
                            ("all_day", flag(item.all_day)),
                            ("done", flag(item.done)),
                            ("overdue", flag(item.overdue)),
                            ("tentative", flag(item.tentative)),
                            ("start", num(item.start_minute)),
                            ("end", num(item.end_minute)),
                            ("hue", q(&item.hue_key)),
                            ("a11y", q(&item.a11y_label)),
                            ("movable", flag(item.movable)),
                            ("minutes", num(item.length_minutes)),
                        ],
                    );
                    if let Some(menu) = &item.menu {
                        menu_of(out, depth + 3, menu);
                    }
                }
            }
        }
        B::CategoryGrid(smart) => {
            let form = if smart.choices { " choices" } else { "" };
            out.line(depth, &format!("category_grid{form}"), &[]);
            for list in smart.tiles.iter() {
                let glyph = list.glyph.clone().unwrap_or_default();
                out.line(
                    depth + 1,
                    "tile",
                    &[
                        ("", q(&list.label)),
                        ("count", q(&list.count_label)),
                        ("sym", q(&glyph.symbol())),
                        ("hue", q(&glyph.hue_key)),
                        ("say", q(&list.a11y_label)),
                        ("", sel(&list.selector_id)),
                    ],
                );
            }
        }
        B::PhotoGrid(grid) => {
            let zoom = wire::RoomPhotoZoom::try_from(grid.zoom)
                .map(|zoom| lower(zoom.as_str_name(), "ROOM_PHOTO_ZOOM_"))
                .unwrap_or_default();
            out.line(
                depth,
                &format!(
                    "photo_grid {zoom}{}{}",
                    if grid.selecting { " selecting" } else { "" },
                    if grid.in_page { " in_page" } else { "" }
                ),
                &[
                    ("next", sel(&grid.next_page_selector_id)),
                    ("next_failed", q(&grid.next_page_failed)),
                ],
            );
            for section in &grid.sections {
                out.line(
                    depth + 1,
                    "section",
                    &[("", q(&section.heading)), ("date", q(&section.date))],
                );
                for tile in &section.tiles {
                    out.line(
                        depth + 2,
                        "tile",
                        &[
                            ("kind", photo_tile_kind(tile.kind)),
                            ("", sel(&tile.selector_id)),
                            (
                                "thumb",
                                q(tile
                                    .thumb
                                    .as_ref()
                                    .map(|thumb| thumb.r#ref.as_str())
                                    .unwrap_or_default()),
                            ),
                            ("a11y", q(&tile.a11y_label)),
                            ("duration", q(&tile.duration_label)),
                            ("badge", q(&tile.badge)),
                            ("starred", flag(tile.starred)),
                            ("selected", flag(tile.selected)),
                            ("original_coming", set(tile.original_coming)),
                        ],
                    );
                }
            }
            if let Some(viewer) = &grid.viewer {
                out.line(
                    depth + 1,
                    "viewer",
                    &[
                        ("index", num(viewer.index)),
                        ("count", num(viewer.count)),
                        ("tile", sel(&viewer.tile_selector_id)),
                        ("previous", q(&viewer.previous_ref)),
                        ("next", q(&viewer.next_ref)),
                        ("details_open", flag(viewer.details_open)),
                        ("slideshow", flag(viewer.slideshow)),
                        ("title", q(&viewer.title)),
                        ("line", q(&viewer.subtitle)),
                        ("close", sel(&viewer.close_selector_id)),
                    ],
                );
                if let Some(current) = &viewer.current {
                    media_of(out, depth + 2, current);
                }
                for verb in &viewer.toolbar {
                    if let Some(action) = &verb.action {
                        let name = if verb.on { "verb on" } else { "verb" };
                        action_of(out, depth + 2, name, action);
                    }
                }
                if let Some(menu) = &viewer.menu {
                    menu_of(out, depth + 2, menu);
                }
                if !viewer.original_note.is_empty() {
                    out.line(depth + 2, "original", &[("", q(&viewer.original_note))]);
                }
                if let Some(load) = &viewer.original_load {
                    action_of(out, depth + 3, "load", load);
                }
                if !viewer.original_error.is_empty() {
                    out.line(
                        depth + 2,
                        "original_error",
                        &[("", q(&viewer.original_error))],
                    );
                }
                if let Some(live) = &viewer.live {
                    live_photo_of(out, depth + 2, live);
                }
                if let Some(info) = &viewer.info {
                    out.line(depth + 2, "info", &[("file", q(&info.file_name))]);
                    if let Some(field) = &info.caption {
                        field_of(out, depth + 3, field);
                    }
                    if let Some(taken) = &info.taken {
                        photo_fact(out, depth + 3, "taken", taken);
                    }
                    if let Some(camera) = &info.camera {
                        out.line(
                            depth + 3,
                            "camera",
                            &[
                                ("model", q(&camera.model)),
                                ("format", q(&camera.format)),
                                ("lens", q(&camera.lens)),
                                ("size", q(&camera.size_line)),
                                ("exposure", q(&camera.exposure.join(" · "))),
                            ],
                        );
                    }
                    for fact in &info.facts {
                        photo_fact(out, depth + 3, "fact", fact);
                    }
                    if let Some(tags) = &info.tags {
                        tags_of(out, depth + 3, tags);
                    }
                }
                for detail in &viewer.details {
                    block_of(out, depth + 2, detail);
                }
            }
        }
        B::NoteEditor(editor) => {
            out.line(
                depth,
                "note_editor",
                &[
                    ("", sel(&editor.selector_id)),
                    ("title", q(&editor.title)),
                    ("rev", num(editor.rev)),
                    ("accepted", num(editor.accepted_seq)),
                    ("read_only", flag(editor.read_only)),
                    ("focused", flag(editor.focused)),
                    ("body_only", flag(editor.body_only)),
                ],
            );
            out.line(depth + 1, "body", &[("", q(&editor.body))]);
            if !editor.byline.is_empty() {
                out.line(depth + 1, "byline", &[("", q(&editor.byline))]);
            }
            rich_of(out, depth + 2, &editor.rich);
            if let Some(caret) = editor.caret {
                let end = editor.caret_end.unwrap_or(caret);
                out.line(depth + 1, "caret", &[("", format!("{caret}..{end}"))]);
            }
            for part in &editor.parts {
                let kind = lower(part.kind().as_str_name(), "ROOM_NOTE_PART_KIND_");
                out.line(
                    depth + 1,
                    "part",
                    &[("", kind), ("", format!("{}..{}", part.start, part.end))],
                );
            }
            for keys in &editor.keys {
                let place = lower(keys.place().as_str_name(), "ROOM_NOTE_PLACE_");
                out.line(depth + 1, "keys", &[("", place)]);
                for key in &keys.keys {
                    note_key_of(out, depth + 2, key);
                }
            }
            if let Some(autosave) = &editor.autosave {
                autosave_of(out, depth + 1, autosave);
            }
            if let Some(suggest) = &editor.suggest {
                suggest_of(out, depth + 1, suggest);
            }
            if let Some(tags) = &editor.tags {
                tags_of(out, depth + 1, tags);
            }
            for detail in &editor.details {
                block_of(out, depth + 1, detail);
            }
            for asset in &editor.assets {
                media_of(out, depth + 1, asset);
            }
        }
        B::PdfPage(page) => pdf_page_of(out, depth, page),
        B::PdfPages(pages) => {
            out.line(depth, "pdf_pages", &[("", q(&pages.caption))]);
            for tile in &pages.pages {
                out.line(
                    depth + 1,
                    "page",
                    &[
                        ("", sel(&tile.selector_id)),
                        ("", q(&tile.label)),
                        ("of", num(tile.page)),
                        ("quarters", num(tile.quarters)),
                        ("picked", flag(tile.picked)),
                        (
                            "a11y",
                            q(tile.file.as_ref().map_or("", |file| file.alt.as_str())),
                        ),
                    ],
                );
                for action in &tile.moves {
                    action_of(out, depth + 2, "move", action);
                }
            }
            if let Some(add) = &pages.add {
                action_of(out, depth + 1, "add", add);
            }
        }
        B::Made(made) => {
            out.line(
                depth,
                "made",
                &[("", q(&made.text)), ("large", flag(made.large))],
            );
            if let Some(again) = &made.again {
                action_of(out, depth + 1, "again", again);
            }
        }
        B::Signature(signature) => {
            out.line(
                depth,
                "signature",
                &[
                    ("", sel(&signature.selector_id)),
                    ("", q(&signature.a11y_label)),
                    ("pad", flag(signature.pad)),
                    ("strokes", num(signature.strokes.len())),
                    ("hint", q(&signature.hint)),
                ],
            );
            if let Some(remove) = &signature.remove {
                action_of(out, depth + 1, "remove", remove);
            }
        }
        B::PhotoCrop(crop) => photo_crop_of(out, depth, crop),
        B::PhotoCircle(circle) => {
            let photo = circle.photo.clone().unwrap_or_default();
            out.line(
                depth,
                "photo_circle",
                &[
                    ("", sel(&circle.selector_id)),
                    ("photo", q(&photo.r#ref)),
                    ("shot", q(&photo.content_hash)),
                    ("alt", q(&photo.alt)),
                    (
                        "crop",
                        format!(
                            "{},{},{},{}",
                            circle.crop_x_milli,
                            circle.crop_y_milli,
                            circle.crop_w_milli,
                            circle.crop_h_milli
                        ),
                    ),
                    ("hint", q(&circle.hint)),
                    ("size", q(&circle.size_label)),
                ],
            );
        }
        B::Chart(chart) => {
            out.line(
                depth,
                "chart",
                &[
                    ("", sel(&chart.selector_id)),
                    ("summary", q(&chart.summary)),
                    ("readout", q(&chart.readout_point_id)),
                    ("empty", q(&chart.empty_sentence)),
                    ("bare", set(chart.bare)),
                    ("compact", set(chart.compact)),
                ],
            );
            for series in &chart.series {
                let mark = wire::RoomChartMark::try_from(series.mark)
                    .map(|mark| lower(mark.as_str_name(), "ROOM_CHART_MARK_"))
                    .unwrap_or_default();
                out.line(
                    depth + 1,
                    &format!("series {mark}"),
                    &[("", q(&series.label)), ("points", num(series.points.len()))],
                );
                for point in &series.points {
                    out.line(
                        depth + 2,
                        "point",
                        &[
                            ("", q(&point.id)),
                            ("xv", num(point.x)),
                            ("yv", num(point.y)),
                            ("y_low", num(point.y_low)),
                            ("y_high", num(point.y_high)),
                            ("x", q(&point.x_label)),
                            ("y", q(&point.y_label)),
                            ("a11y", q(&point.a11y_label)),
                            ("running", flag(point.running)),
                        ],
                    );
                }
            }
            for rule in &chart.rules {
                out.line(
                    depth + 1,
                    "rule",
                    &[("", q(&rule.label)), ("tone", tone(rule.tone))],
                );
            }
            for tick in &chart.x_ticks {
                out.line(
                    depth + 1,
                    "x_tick",
                    &[("at", num(tick.at)), ("", q(&tick.label))],
                );
            }
            for tick in &chart.y_ticks {
                out.line(
                    depth + 1,
                    "y_tick",
                    &[("at", num(tick.at)), ("", q(&tick.label))],
                );
            }
        }
    }
}

fn pdf_rect(rect: Option<&wire::RoomPdfRect>) -> String {
    rect.map(|rect| format!("{:.1},{:.1},{:.1},{:.1}", rect.x, rect.y, rect.w, rect.h))
        .unwrap_or_default()
}

fn pdf_page_of(out: &mut Out, depth: usize, page: &wire::RoomPdfPage) {
    let tool = wire::RoomPdfTool::try_from(page.tool)
        .ok()
        .filter(|tool| *tool != wire::RoomPdfTool::Unspecified)
        .map(|tool| lower(tool.as_str_name(), "ROOM_PDF_TOOL_"))
        .unwrap_or_default();
    out.line(
        depth,
        "pdf_page",
        &[
            ("", sel(&page.selector_id)),
            ("page", format!("{}/{}", page.page, page.pages)),
            ("size", format!("{:.0}x{:.0}", page.width, page.height)),
            ("tool", tool),
            (
                "ink",
                page.ink
                    .as_ref()
                    .map(|ink| format!("{:06X}", ink.rgb))
                    .unwrap_or_default(),
            ),
            ("find", q(&page.find)),
            ("current", num(page.find_current)),
            ("caption", q(&page.caption)),
        ],
    );
    for (name, key) in [("previous", &page.previous_page), ("next", &page.next_page)] {
        if let Some(key) = key {
            action_of(out, depth + 1, name, key);
        }
    }
    for mark in &page.marks {
        out.line(
            depth + 1,
            "mark",
            &[
                ("", sel(&mark.selector_id)),
                ("", q(&mark.label)),
                ("washes", num(mark.washes.len())),
                ("strokes", num(mark.strokes.len())),
                (
                    "words",
                    q(mark.text.as_ref().map_or("", |text| text.words.as_str())),
                ),
                ("box", pdf_rect(mark.r#box.as_ref())),
                ("picked", flag(mark.picked)),
                ("move", sel(&mark.move_selector_id)),
            ],
        );
        for action in mark.remove.iter().chain(&mark.moves) {
            action_of(out, depth + 2, "action", action);
        }
    }
    for field in &page.fields {
        out.line(
            depth + 1,
            "field",
            &[
                ("", sel(&field.selector_id)),
                ("", q(&field.label)),
                ("value", q(&field.value)),
                ("on", flag(field.on)),
                ("current", flag(field.current)),
                ("read_only", flag(field.read_only)),
                ("box", pdf_rect(field.r#box.as_ref())),
            ],
        );
    }
}

fn media_of(out: &mut Out, depth: usize, media: &wire::RoomMedia) {
    let kind = wire::RoomMediaKind::try_from(media.kind)
        .map(|kind| lower(kind.as_str_name(), "ROOM_MEDIA_KIND_"))
        .unwrap_or_default();
    out.line(
        depth,
        &format!("media {kind}"),
        &[
            ("", sel(&media.selector_id)),
            (
                "thumb",
                q(&media
                    .thumb
                    .as_ref()
                    .map(|t| t.r#ref.clone())
                    .unwrap_or_default()),
            ),
            ("caption", q(&media.caption)),
            ("open", q(&media.open_label)),
            ("duration", q(&media.duration_label)),
        ],
    );
}

fn rgb_of(rgb: u32) -> String {
    format!("{rgb:06x}")
}

fn colours_of(colours: Option<&wire::RoomPhotoColours>) -> String {
    let Some(colours) = colours.filter(|colours| !colours.unchanged) else {
        return String::new();
    };
    let matrix = colours
        .matrix
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let curve = colours
        .curve
        .iter()
        .step_by(51)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    format!("{matrix}/{curve}")
}

fn live_photo_of(out: &mut Out, depth: usize, live: &wire::RoomLivePhoto) {
    out.line(
        depth,
        "live",
        &[
            ("", q(&live.badge)),
            ("", q(&live.badge_icon)),
            ("clip", set(!live.motion_ref.is_empty())),
            ("plays", num(live.plays)),
            ("sound", flag(live.sound_on)),
            ("hint", q(&live.hold_hint)),
            ("note", q(&live.note)),
            ("error", q(&live.error)),
        ],
    );
    for (name, action) in [
        ("play", &live.play),
        ("sound", &live.sound),
        ("get", &live.get),
    ] {
        if let Some(action) = action {
            action_of(out, depth + 1, name, action);
        }
    }
}

fn photo_crop_of(out: &mut Out, depth: usize, crop: &wire::RoomPhotoCrop) {
    if let Some(trim) = &crop.trim {
        out.line(
            depth,
            "trim",
            &[
                ("", sel(&crop.selector_id)),
                ("", q(&trim.kept_label)),
                ("start", num(trim.start_ms)),
                ("", q(&trim.start_label)),
                ("end", num(trim.end_ms)),
                ("", q(&trim.end_label)),
                ("length", num(trim.length_ms)),
            ],
        );
        for (name, step) in [
            (&trim.start_name, &trim.start_earlier),
            (&trim.start_name, &trim.start_later),
            (&trim.end_name, &trim.end_earlier),
            (&trim.end_name, &trim.end_later),
        ] {
            if let Some(step) = step {
                action_of(out, depth + 1, name, step);
            }
        }
        return;
    }
    if let Some(slider) = &crop.slider {
        out.line(
            depth,
            "slider",
            &[
                ("", sel(&crop.selector_id)),
                ("", q(&slider.label)),
                ("value", q(&slider.value_label)),
                ("at", num(slider.value)),
                ("least", num(slider.least)),
                ("most", num(slider.most)),
            ],
        );
        return;
    }
    let photo = crop
        .photo
        .as_ref()
        .map(|thumb| thumb.r#ref.clone())
        .unwrap_or_default();
    let stage = match crop.stage() {
        wire::RoomPhotoStage::Unspecified => String::new(),
        stage => lower(stage.as_str_name(), "ROOM_PHOTO_STAGE_"),
    };
    out.line(
        depth,
        "photo_crop",
        &[
            ("", sel(&crop.selector_id)),
            ("photo", q(&photo)),
            ("stage", stage),
            ("aspect", num(crop.aspect_milli)),
            ("quarters", num(crop.quarters)),
            ("flip", flag(crop.flip_horizontal)),
            (
                "crop",
                format!(
                    "{},{},{},{}",
                    crop.crop_x_milli, crop.crop_y_milli, crop.crop_w_milli, crop.crop_h_milli
                ),
            ),
            ("straighten", num(crop.straighten)),
            ("colours", colours_of(crop.colours.as_ref())),
            ("badge", q(&crop.badge)),
            ("histogram_wanted", set(crop.histogram_wanted)),
            ("hint", q(&crop.hint)),
            (
                "cut",
                crop.cut
                    .as_ref()
                    .map(|cut| {
                        let sound = if cut.keep_sound { "sound" } else { "no sound" };
                        format!("{}..{} {sound}", cut.start_ms, cut.end_ms)
                    })
                    .unwrap_or_default(),
            ),
            ("play", q(&crop.play_label)),
        ],
    );
    if let Some(compare) = &crop.compare {
        action_of(out, depth + 1, "compare", compare);
    }
    if let Some(drawing) = &crop.drawing {
        drawing_of(out, depth + 1, drawing);
    }
}

fn drawing_of(out: &mut Out, depth: usize, drawing: &wire::RoomPhotoDrawing) {
    let tool = match drawing.tool() {
        wire::RoomPhotoDrawTool::Unspecified => String::new(),
        tool => lower(tool.as_str_name(), "ROOM_PHOTO_DRAW_TOOL_"),
    };
    out.line(
        depth,
        "drawing",
        &[("tool", tool), ("pen", set(drawing.pen.is_some()))],
    );
    for mark in &drawing.marks {
        let (name, at) = match mark.kind.as_ref() {
            Some(wire::room_photo_mark::Kind::Stroke(stroke)) => (
                "stroke",
                format!("{}*{}", stroke.width, stroke.points.len() / 2),
            ),
            Some(wire::room_photo_mark::Kind::Words(words)) => {
                ("words", format!("{}@{},{}", words.size, words.x, words.y))
            }
            None => continue,
        };
        out.line(
            depth + 1,
            name,
            &[
                ("", q(&mark.a11y_label)),
                ("at", at),
                ("rgb", rgb_of(mark.rgb)),
                ("opacity", num(mark.opacity_percent)),
                ("selected", set(mark.selected)),
            ],
        );
    }
}

fn choice_of(out: &mut Out, depth: usize, head: &str, choice: &wire::RoomChoice) {
    let style = wire::RoomChoiceStyle::try_from(choice.style)
        .map(|style| lower(style.as_str_name(), "ROOM_CHOICE_STYLE_"))
        .unwrap_or_default();
    out.line(
        depth,
        &format!("{head} {style}"),
        &[
            ("", q(&choice.label)),
            ("multiple", flag(choice.multiple)),
            ("", sel(&choice.selector_id)),
        ],
    );
    for option in &choice.options {
        out.line(
            depth + 1,
            "option",
            &[
                ("", q(&option.label)),
                ("id", q(&option.id)),
                ("rgb", option.rgb.map(rgb_of).unwrap_or_default()),
                ("colours", colours_of(option.colours.as_ref())),
                ("selected", flag(option.selected)),
            ],
        );
    }
}

fn note_key_of(out: &mut Out, depth: usize, key: &wire::RoomNoteKey) {
    let action = key.action.clone().unwrap_or_default();
    out.line(
        depth,
        "key",
        &[
            ("", q(&action.label)),
            ("sym", q(&action.symbol())),
            ("in_row", set(key.in_row)),
            ("divided", set(key.divided)),
            ("destructive", set(action.destructive)),
        ],
    );
    for item in &key.menu {
        note_key_of(out, depth + 1, item);
    }
}

fn rich_of(out: &mut Out, depth: usize, lines: &[wire::RoomRichLine]) {
    for line in lines {
        let kind = match line.kind() {
            wire::RoomRichLineKind::Heading => "heading",
            wire::RoomRichLineKind::Bullet => "bullet",
            wire::RoomRichLineKind::Numbered => "numbered",
            wire::RoomRichLineKind::Check => "check",
            wire::RoomRichLineKind::Quote => "quote",
            wire::RoomRichLineKind::Blank => "blank",
            wire::RoomRichLineKind::Table => "table",
            wire::RoomRichLineKind::Code => "code_block",
            wire::RoomRichLineKind::Picture => "picture",
            _ => "para",
        };
        out.line(
            depth,
            kind,
            &[
                ("", line.marker.clone()),
                ("level", num(line.level)),
                ("depth", num(line.depth)),
                ("done", flag(line.done)),
                ("", sel(&line.toggle_selector_id)),
            ],
        );
        spans_of(out, depth + 1, &line.spans);
        for (row, held) in line.table.iter().flat_map(|table| &table.rows).enumerate() {
            for (column, cell) in held.cells.iter().enumerate() {
                out.line(
                    depth + 1,
                    "cell",
                    &[("", format!("{row}/{column}")), ("", q(&cell.text))],
                );
                spans_of(out, depth + 2, &cell.spans);
            }
        }
        if let Some(code) = &line.code {
            out.line(
                depth + 1,
                "text",
                &[("label", q(&code.label)), ("", q(&code.text))],
            );
            if let Some(copy) = &code.copy {
                action_of(out, depth + 1, "copy", copy);
            }
        }
        if let Some(picture) = &line.picture {
            out.line(depth + 1, "caption", &[("", q(&picture.caption))]);
            if let Some(media) = &picture.media {
                media_of(out, depth + 1, media);
            }
            if let Some(menu) = &picture.menu {
                menu_of(out, depth + 1, menu);
            }
        }
    }
}

fn spans_of(out: &mut Out, depth: usize, spans: &[wire::RoomRichSpan]) {
    for span in spans {
        let kind = match span.kind() {
            wire::RoomRichSpanKind::Code => "code",
            wire::RoomRichSpanKind::Link => "link",
            wire::RoomRichSpanKind::Mention => "mention",
            wire::RoomRichSpanKind::Missing => "missing",
            wire::RoomRichSpanKind::Trashed => "trashed",
            wire::RoomRichSpanKind::Added => "added",
            wire::RoomRichSpanKind::Removed => "removed",
            wire::RoomRichSpanKind::Web => "web",
            _ => "text",
        };
        out.line(
            depth,
            kind,
            &[
                ("", q(&span.text)),
                ("bold", flag(span.bold)),
                ("italic", flag(span.italic)),
                ("strike", set(span.strike)),
                ("highlight", set(span.highlight)),
                ("url", set(!span.url.is_empty())),
                ("hue", span.hue_key.clone()),
                ("", sel(&span.selector_id)),
            ],
        );
        if let Some(menu) = &span.menu {
            menu_of(out, depth + 1, menu);
        }
    }
}

fn photo_fact(out: &mut Out, depth: usize, name: &str, fact: &wire::RoomPhotoFact) {
    let glyph = q(&fact.icon);
    out.line(
        depth,
        name,
        &[
            ("", sel(&fact.selector_id)),
            ("sym", glyph),
            ("label", q(&fact.label)),
            ("value", q(&fact.value)),
        ],
    );
    for link in &fact.links {
        action_of(out, depth + 1, "link", link);
    }
}

fn tags_of(out: &mut Out, depth: usize, tags: &wire::RoomTags) {
    out.line(
        depth,
        "tags",
        &[
            ("", sel(&tags.selector_id)),
            ("", chips_of(&tags.chips)),
            ("a11y", q(&tags.a11y_label)),
            ("close", sel(&tags.close_selector_id)),
        ],
    );
    if let Some(add) = &tags.add {
        action_of(out, depth + 1, "add", add);
    }
    if let Some(input) = &tags.input {
        field_of(out, depth + 1, input);
    }
}

fn suggest_of(out: &mut Out, depth: usize, suggest: &wire::RoomNoteMentionSuggest) {
    out.line(
        depth,
        "suggest",
        &[
            ("trigger", q(&suggest.trigger)),
            ("query", q(&suggest.query)),
        ],
    );
    for candidate in &suggest.candidates {
        out.line(
            depth + 1,
            "candidate",
            &[
                ("", q(&candidate.title)),
                ("noun", q(&candidate.noun)),
                ("", sel(&candidate.selector_id)),
            ],
        );
    }
}

fn autosave_of(out: &mut Out, depth: usize, autosave: &wire::RoomAutosave) {
    let phase = wire::RoomAutosavePhase::try_from(autosave.phase)
        .map(|phase| lower(phase.as_str_name(), "ROOM_AUTOSAVE_PHASE_"))
        .unwrap_or_default();
    out.line(
        depth,
        &format!("autosave {phase}"),
        &[
            ("", q(&autosave.label)),
            ("refused", flag(autosave.refused)),
            (
                "reload",
                format!(
                    "{}{}",
                    q(&autosave.reload_label),
                    sel(&autosave.reload_selector_id)
                ),
            ),
        ],
    );
}

fn field_of(out: &mut Out, depth: usize, field: &wire::RoomField) {
    use wire::room_field::Input as I;
    let head = match &field.input {
        Some(I::Text(text)) if text.kind() == wire::RoomTextKind::Search => "search",
        Some(I::Text(_)) => "text",
        Some(I::Money(_)) => "money",
        Some(I::Moment(_)) => "moment",
        Some(I::Choice(_)) => "choice",
        Some(I::Toggle(_)) => "toggle",
        Some(I::Item(_)) => "item",
        Some(I::File(_)) => "file",
        Some(I::Secret(_)) => "secret",
        Some(I::Slider(_)) => "slider",
        None => "field",
    };
    let value = match &field.input {
        Some(I::Text(text)) if text.compact => {
            format!("{} rev={} compact", q(&text.value), text.rev)
        }
        Some(I::Text(text)) => format!("{} rev={}", q(&text.value), text.rev),
        Some(I::Money(money)) => format!(
            "{} minor={} currency={} exponent={}",
            q(&money.display),
            money.minor,
            q(&money.currency),
            money.exponent
        ),
        Some(I::Moment(moment)) => format!(
            "{}{}{} value={} zone={}{}",
            q(&moment.display),
            named("day", &moment.day_label),
            named("time", &moment.time_label),
            q(&moment.value),
            q(&moment.zone),
            if moment.month_open { " month_open" } else { "" }
        ),
        Some(I::Toggle(toggle)) => if toggle.on { "on" } else { "off" }.to_owned(),
        Some(I::Item(pick)) => q(&pick.display),
        Some(I::File(pick)) => q(&pick.display),
        Some(I::Slider(slider)) => {
            format!("{} of {}..{}", slider.value, slider.least, slider.most)
        }
        Some(I::Secret(secret)) => match (secret.value.is_empty(), secret.shown) {
            (true, _) => "secret".to_owned(),
            (false, true) => "secret given shown".to_owned(),
            (false, false) => "secret given".to_owned(),
        },
        _ => String::new(),
    };
    out.line(
        depth,
        head,
        &[
            ("", sel(&field.selector_id)),
            ("", q(&field.label)),
            ("", value),
            ("hint", q(&field.hint)),
            ("note", q(&field.note)),
            ("error", q(&field.error)),
            ("required", flag(field.required)),
            ("focused", flag(field.focused)),
        ],
    );
    if let Some(action) = &field.accessory {
        action_of(out, depth + 1, "action", action);
    }
    match &field.input {
        Some(I::Choice(choice)) => {
            for option in &choice.options {
                out.line(
                    depth + 1,
                    "option",
                    &[
                        ("", q(&option.label)),
                        ("meta", q(&option.meta)),
                        ("selected", flag(option.selected)),
                    ],
                );
            }
        }
        Some(I::Text(text)) => {
            if !text.read_words.is_empty() {
                out.line(depth + 1, "read", &[("", q(&text.read_words.join(" | ")))]);
            }
            if !text.chips.is_empty() {
                out.line(depth + 1, "chips", &[("", chips_of(&text.chips))]);
            }
            if let Some(suggest) = &text.suggest {
                suggest_of(out, depth + 1, suggest);
            }
        }
        _ => {}
    }
}

fn form_of(out: &mut Out, depth: usize, form: &wire::RoomForm) {
    out.line(depth, "form", &[("stacked", flag(form.stacked))]);
    for field in &form.fields {
        field_of(out, depth + 1, field);
    }
    for repeat in &form.repeats {
        out.line(
            depth + 1,
            "repeat",
            &[("", q(&repeat.label)), ("", sel(&repeat.selector_id))],
        );
        for group in &repeat.rows {
            out.line(
                depth + 2,
                "group",
                &[
                    ("", sel(&group.selector_id)),
                    ("remove", sel(&group.remove_selector_id)),
                ],
            );
            for field in &group.fields {
                field_of(out, depth + 3, field);
            }
        }
        if !repeat.note.is_empty() {
            out.line(
                depth + 2,
                "note",
                &[("", q(&repeat.note)), ("", tone(repeat.note_tone))],
            );
        }
        if let Some(add) = &repeat.add {
            action_of(out, depth + 2, "add", add);
        }
    }
    match &form.save {
        Some(wire::room_form::Save::Autosave(autosave)) => autosave_of(out, depth + 1, autosave),
        Some(wire::room_form::Save::Explicit(explicit)) => out.line(
            depth + 1,
            "explicit",
            &[
                (
                    "save",
                    format!(
                        "{}{}",
                        q(&explicit.save_label),
                        sel(&explicit.save_selector_id)
                    ),
                ),
                (
                    "cancel",
                    format!(
                        "{}{}",
                        q(&explicit.cancel_label),
                        sel(&explicit.cancel_selector_id)
                    ),
                ),
                ("save_disabled", flag(!explicit.save_enabled)),
                ("dirty", flag(explicit.dirty)),
                ("drafted", flag(explicit.drafted)),
            ],
        ),
        None => {}
    }
}

/// Compare `room` with the golden file `name` under `tests/rooms/`. With
/// `CENTRAID_BLESS=1` outside CI the file is written; otherwise a missing or
/// different file fails with both texts.
///
/// # Panics
/// When the snapshot differs from the golden file, or there is none.
pub fn assert_room(name: &str, room: &wire::Room) {
    assert_text(name, &render(room));
}

/// [`assert_room`] for text already rendered.
///
/// # Panics
/// When the text differs from the golden file, or there is none.
pub fn assert_text(name: &str, text: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("rooms")
        .join(format!("{name}.txt"));
    compare_or_bless(
        &path,
        text,
        std::env::var_os("CENTRAID_BLESS").as_deref(),
        std::env::var_os("CI").as_deref(),
    )
    .unwrap_or_else(|reason| panic!("room `{name}` differs from {}: {reason}", path.display()));
}

fn bless_enabled(bless: Option<&OsStr>, ci: Option<&OsStr>) -> bool {
    bless == Some(OsStr::new("1")) && ci.is_none()
}

fn compare_or_bless(
    path: &std::path::Path,
    text: &str,
    bless: Option<&OsStr>,
    ci: Option<&OsStr>,
) -> Result<(), String> {
    if bless_enabled(bless, ci) {
        std::fs::create_dir_all(path.parent().expect("a parent"))
            .map_err(|error| format!("could not create rooms directory: {error}"))?;
        std::fs::write(path, text)
            .map_err(|error| format!("could not write golden file: {error}"))?;
        return Ok(());
    }
    let want = std::fs::read_to_string(path).map_err(|_| {
        "no golden file; run with CENTRAID_BLESS=1 outside CI, then read it before committing"
            .to_owned()
    })?;
    if want == text {
        Ok(())
    } else {
        Err(format!(
            "expected:\n{want}\nactual:\n{text}\nrun with CENTRAID_BLESS=1 outside CI only if the change is meant"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_highlights_use_utf16_offsets_after_an_emoji() {
        assert_eq!(
            q_highlighted(
                "😀 Café",
                &[wire::RoomHighlight {
                    start: 3,
                    length: 4,
                }],
            ),
            "\"😀 ⟦Café⟧\""
        );
    }

    #[test]
    fn blessing_requires_the_exact_opt_in_and_is_disabled_in_ci() {
        assert!(bless_enabled(Some(OsStr::new("1")), None));
        assert!(!bless_enabled(Some(OsStr::new("0")), None));
        assert!(!bless_enabled(Some(OsStr::new("")), None));
        assert!(!bless_enabled(None, None));
        assert!(!bless_enabled(Some(OsStr::new("1")), Some(OsStr::new("1"))));
    }

    #[test]
    fn bless_zero_still_compares_and_fails_on_a_difference() {
        let root = std::env::temp_dir().join(format!("centraid-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("test directory");
        let path = root.join("room.txt");
        std::fs::write(&path, "expected").expect("golden");
        let error = compare_or_bless(&path, "actual", Some(OsStr::new("0")), None)
            .expect_err("zero must compare and fail");
        assert!(error.contains("expected"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("golden remains"),
            "expected"
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn ci_refuses_blessing_and_preserves_the_existing_golden() {
        let root = tempfile::tempdir().expect("temporary snapshot root");
        let path = root.path().join("rooms/room.txt");
        std::fs::create_dir_all(path.parent().expect("golden parent")).expect("directory");
        std::fs::write(&path, "expected").expect("golden");

        let error = compare_or_bless(
            &path,
            "actual",
            Some(OsStr::new("1")),
            Some(OsStr::new("true")),
        )
        .expect_err("CI must compare instead of blessing");

        assert!(error.contains("expected"), "{error}");
        assert_eq!(
            std::fs::read_to_string(path).expect("golden remains readable"),
            "expected"
        );
    }
}
