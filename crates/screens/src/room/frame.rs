//! Shared frame slots that each room screen fills.

use centraid_api_proto::core_v1 as wire;

use super::selector::{Handler, Sel};
use super::ui::Ui;

pub struct Frame(wire::Room);

#[must_use]
pub fn search_slot(sel: &mut Sel, ui: &Ui, placeholder: &str) -> wire::RoomSearch {
    let open = ui.search_open();
    wire::RoomSearch {
        open,
        selector_id: if open {
            sel.on(ui.search_selector_id(), Handler::SearchTerm)
        } else {
            sel.on("search", Handler::SearchOpen)
        },
        close_selector_id: if open {
            sel.on("search/close", Handler::SearchClose)
        } else {
            String::new()
        },
        term: ui.search_term().to_owned(),
        accepted_seq: ui.fields.get("search").map_or(0, |field| field.seq()),
        placeholder: placeholder.to_owned(),
        verbatim: true,
        ..wire::RoomSearch::default()
    }
}

#[must_use]
pub fn room(kind: wire::RoomKind, key: &str) -> Frame {
    Frame(wire::Room {
        kind: kind as i32,
        key: key.to_owned(),
        header: Some(wire::RoomHeader::default()),
        ..wire::Room::default()
    })
}

impl Frame {
    fn header(&mut self) -> &mut wire::RoomHeader {
        self.0.header.get_or_insert_with(wire::RoomHeader::default)
    }

    #[must_use]
    pub fn title(mut self, title: &str) -> Self {
        self.header().title = title.to_owned();
        self
    }

    #[must_use]
    pub fn mark(mut self, mark: wire::CourtyardMark) -> Self {
        self.header().mark = Some(mark);
        self
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: &str) -> Self {
        self.header().subtitle = subtitle.to_owned();
        self
    }

    #[must_use]
    pub fn small(mut self) -> Self {
        self.header().small = true;
        self
    }

    #[must_use]
    pub fn crumbs(mut self, crumbs: Vec<wire::RoomCrumb>, caption: &str) -> Self {
        let header = self.header();
        header.crumbs = crumbs;
        header.crumbs_caption = caption.to_owned();
        self
    }

    /// Home's vault lockup: the mark and the line under the name. The title is the vault's name.
    #[must_use]
    pub fn lockup(mut self, lockup: wire::RoomLockup) -> Self {
        self.header().lockup = Some(lockup);
        self
    }

    /// A scope line the member can clear (✕).
    #[must_use]
    pub fn scope(mut self, sel: &mut Sel, subtitle: &str, clear: Handler) -> Self {
        let id = sel.on("subtitle/clear", clear);
        let header = self.header();
        header.subtitle = subtitle.to_owned();
        header.subtitle_clear_selector_id = id;
        self
    }

    /// Back to the named parent, whose label Rust computed.
    #[must_use]
    pub fn back(self, sel: &mut Sel, label: &str) -> Self {
        self.back_to(sel, label, Handler::Back)
    }

    /// Back to the page this one was opened from, named by its title; `fallback` names it when
    /// this page was opened alone.
    #[must_use]
    pub fn back_from(self, b: &mut super::screen::Build<'_>, fallback: &str) -> Self {
        let label = b.parent_or(fallback);
        self.back(&mut b.sel, &label)
    }

    /// A chevron after the title opens this menu.
    #[must_use]
    pub fn title_menu(mut self, menu: wire::RoomMenu) -> Self {
        self.header().title_menu = Some(menu);
        self
    }

    #[must_use]
    pub fn back_to(mut self, sel: &mut Sel, label: &str, handler: Handler) -> Self {
        self.header().back = Some(wire::RoomBack {
            label: label.to_owned(),
            selector_id: sel.on("back", handler),
            shown: back_shown(label),
        });
        self
    }

    #[must_use]
    pub fn key(
        mut self,
        sel: &mut Sel,
        id: &str,
        role: wire::RoomKeyRole,
        icon: &str,
        label: &str,
        handler: Handler,
    ) -> Self {
        self.header().keys.push(wire::RoomKey {
            selector_id: sel.on(id, handler),
            role: role as i32,
            icon: icon.to_owned(),
            label: label.to_owned(),
            enabled: true,
            menu: None,
            ..wire::RoomKey::default()
        });
        self
    }

    /// The detail page's floating row of verbs: `(id, icon, label, destructive, on, handler)`.
    #[must_use]
    pub fn action_bar(
        mut self,
        sel: &mut Sel,
        keys: Vec<(&str, &str, &str, bool, bool, Handler)>,
    ) -> Self {
        self.0.action_bar = Some(wire::RoomActionBar {
            keys: keys
                .into_iter()
                .map(
                    |(id, icon, label, destructive, on, handler)| wire::RoomBarKey {
                        selector_id: sel.on(id, handler),
                        icon: icon.to_owned(),
                        label: label.to_owned(),
                        destructive,
                        on,
                        disabled: false,
                    },
                )
                .collect(),
            labelled: false,
        });
        self
    }

    #[must_use]
    pub fn timer(mut self, timer: Option<wire::RoomTimer>) -> Self {
        self.0.timer = timer;
        self
    }

    /// The tools of a page being worked on, each with its words under its glyph:
    /// `(id, icon, label, on, enabled, handler)`.
    #[must_use]
    pub fn tool_bar(
        mut self,
        sel: &mut Sel,
        keys: Vec<(&str, &str, String, bool, bool, Handler)>,
    ) -> Self {
        self.0.action_bar = Some(wire::RoomActionBar {
            keys: keys
                .into_iter()
                .map(|(id, icon, label, on, enabled, handler)| wire::RoomBarKey {
                    selector_id: sel.on(id, handler),
                    icon: icon.to_owned(),
                    label,
                    destructive: false,
                    on,
                    disabled: !enabled,
                })
                .collect(),
            labelled: true,
        });
        self
    }

    /// The bar that floats over the page's foot.
    #[must_use]
    pub fn float_bar(mut self, bar: wire::RoomFloatBar) -> Self {
        self.0.float_bar = Some(bar);
        self
    }

    /// The header's one verb, live while `enabled`.
    #[must_use]
    pub fn verb(self, sel: &mut Sel, label: &str, enabled: bool, handler: Handler) -> Self {
        let mut frame = self.key(
            sel,
            "header/verb",
            wire::RoomKeyRole::Verb,
            "",
            label,
            handler,
        );
        if let Some(key) = frame.header().keys.last_mut() {
            key.enabled = enabled;
        }
        frame
    }

    /// The page's one verb, pinned under the scrolling blocks.
    #[must_use]
    pub fn foot(mut self, action: wire::RoomAction) -> Self {
        self.0.foot = Some(action);
        self
    }

    /// What the foot says above and under its button.
    #[must_use]
    pub fn foot_text(mut self, caption: &str, note: &str) -> Self {
        self.0.foot_caption = caption.to_owned();
        self.0.foot_note = note.to_owned();
        self
    }

    /// The foot's caption leads in bold and its note follows, both above the button.
    #[must_use]
    pub fn foot_intro(mut self) -> Self {
        self.0.foot_intro = true;
        self
    }

    /// A leading chip in place of the title (Calendar's "‹ November").
    #[must_use]
    pub fn lead(mut self, lead: wire::RoomKey) -> Self {
        self.header().lead = Some(lead);
        self
    }

    /// A menu key with its own icon (Calendar's layout key).
    #[must_use]
    pub fn menu_key_icon(
        mut self,
        sel: &mut Sel,
        id: &str,
        icon: &str,
        label: &str,
        menu: wire::RoomMenu,
    ) -> Self {
        self.header().keys.push(wire::RoomKey {
            selector_id: sel.anchor(id),
            role: wire::RoomKeyRole::Menu as i32,
            icon: icon.to_owned(),
            label: label.to_owned(),
            enabled: true,
            menu: Some(menu),
            ..wire::RoomKey::default()
        });
        self
    }

    /// The plus, solid like every other plus, whose choices open under it.
    #[must_use]
    pub fn add_menu(mut self, sel: &mut Sel, id: &str, label: &str, menu: wire::RoomMenu) -> Self {
        self.header().keys.push(wire::RoomKey {
            selector_id: sel.anchor(id),
            role: wire::RoomKeyRole::Add as i32,
            icon: "Plus".to_owned(),
            label: label.to_owned(),
            enabled: true,
            menu: Some(menu),
            ..wire::RoomKey::default()
        });
        self
    }

    /// A "…" key whose menu holds the page's less common verbs.
    #[must_use]
    pub fn menu_key(mut self, sel: &mut Sel, id: &str, label: &str, menu: wire::RoomMenu) -> Self {
        self.header().keys.push(wire::RoomKey {
            selector_id: sel.anchor(id),
            role: wire::RoomKeyRole::Menu as i32,
            icon: "MoreHoriz".to_owned(),
            label: label.to_owned(),
            enabled: true,
            menu: Some(menu),
            ..wire::RoomKey::default()
        });
        self
    }

    /// The funnel: the menu (sort, view) and the filters, which live in their own sheet opened from
    /// the menu's Filter item. Solid when filtering; "Clear filters" heads the sheet.
    #[must_use]
    pub fn filter(
        self,
        sel: &mut Sel,
        menu: wire::RoomMenu,
        filters: Vec<wire::RoomMenuSection>,
        ui: &Ui,
    ) -> Self {
        self.funnel(sel, menu, filters, ui, None)
    }

    fn funnel(
        mut self,
        sel: &mut Sel,
        mut menu: wire::RoomMenu,
        filters: Vec<wire::RoomMenuSection>,
        ui: &Ui,
        select: Option<wire::RoomMenuItem>,
    ) -> Self {
        let filtering = ui.filtering();
        let clear_selector_id = sel.on("filter/clear", Handler::FilterClear);
        let mut labels = Vec::new();
        for section in filters.iter().chain(&menu.sections) {
            active_labels(&section.items, ui, &mut labels);
        }
        let summary = if filtering {
            labels.join(" · ")
        } else {
            String::new()
        };
        let chip = (!summary.is_empty()).then(|| wire::RoomChip {
            label: summary.clone(),
            tone: wire::RoomTone::Unspecified as i32,
            remove_selector_id: clear_selector_id.clone(),
            icon: String::new(),
            selector_id: String::new(),
            remove_label: String::new(),
        });
        let sheet = (!filters.is_empty()).then(|| {
            let mut sections = filters;
            if filtering {
                let clear = wire::RoomMenuItem {
                    selector_id: clear_selector_id.clone(),
                    label: crate::strings::shared::kit_clear_filters(crate::strings::Locale::En),
                    enabled: true,
                    ..wire::RoomMenuItem::default()
                };
                sections.insert(0, super::blocks::menu_section("", vec![clear]));
            }
            let title = crate::strings::shared::kit_filter(crate::strings::Locale::En);
            wire::RoomMenu {
                title: title.clone(),
                sheet: true,
                ..super::blocks::menu("filter/sheet", sections, sel)
            }
        });
        let mut names = Vec::new();
        if let Some(item) = &select {
            names.push(item.label.as_str());
        }
        if let Some(sheet) = &sheet {
            names.push(sheet.title.as_str());
        }
        names.extend(
            menu.sections
                .iter()
                .map(|s| s.heading.as_str())
                .filter(|h| !h.trim().is_empty()),
        );
        let accessibility_label = if names.is_empty() {
            crate::strings::shared::kit_filter(crate::strings::Locale::En)
        } else {
            names.join(", ")
        };
        if let Some(sheet) = &sheet
            && (!menu.sections.is_empty() || select.is_some())
        {
            let open = wire::RoomMenuItem {
                selector_id: sel.anchor("filter/open"),
                label: sheet.title.clone(),
                secondary: summary,
                enabled: true,
                chevron: true,
                opens_filters: true,
                ..wire::RoomMenuItem::default()
            };
            menu.sections
                .insert(0, super::blocks::menu_section("", vec![open]));
        }
        if let Some(select) = select {
            menu.sections
                .insert(0, super::blocks::menu_section("", vec![select]));
        }
        self.header().filter = Some(wire::RoomFilterMenu {
            accessibility_label,
            menu: Some(menu),
            filtering,
            clear_selector_id,
            chip,
            show_label: if sheet.is_some() {
                crate::strings::shared::kit_done(crate::strings::Locale::En)
            } else {
                String::new()
            },
            filters: sheet,
        });
        self
    }

    /// The filter sheet's action says how many items the page shows: "Show 12", "Show 50+" while
    /// there are more to load.
    #[must_use]
    pub fn filter_count(mut self, count: usize, more: bool) -> Self {
        if let Some(filter) = self.header().filter.as_mut() {
            let plus = if more { "+" } else { "" };
            filter.show_label = crate::strings::fill(
                &crate::strings::shared::kit_show_count(crate::strings::Locale::En),
                &[("n", &format!("{count}{plus}"))],
            );
        }
        self
    }

    /// A filter the device keeps (not one of this page's `Ui`): lights the funnel, names itself in
    /// the chip, and puts "Clear filters" first in the menu. That one verb clears the page's own
    /// filters too.
    #[must_use]
    pub fn kept_filter(mut self, sel: &mut Sel, label: &str, tag: &str) -> Self {
        let clear_item = wire::RoomMenuItem {
            selector_id: sel.rebind("filter/clear", Handler::ClearKept(tag.to_owned())),
            label: crate::strings::shared::kit_clear_filters(crate::strings::Locale::En),
            enabled: true,
            ..wire::RoomMenuItem::default()
        };
        if let Some(filter) = self.header().filter.as_mut() {
            filter.filtering = true;
            filter.clear_selector_id.clone_from(&clear_item.selector_id);
            let label = match filter.chip.take() {
                Some(chip) => format!("{} · {label}", chip.label),
                None => label.to_owned(),
            };
            filter.chip = Some(wire::RoomChip {
                label,
                tone: wire::RoomTone::Unspecified as i32,
                remove_selector_id: clear_item.selector_id.clone(),
                icon: String::new(),
                selector_id: String::new(),
                remove_label: String::new(),
            });
            if let Some(menu) = filter.menu.as_mut() {
                menu.sections
                    .insert(0, super::blocks::menu_section("", vec![clear_item]));
            }
        }
        self
    }

    #[must_use]
    pub fn filter_select(
        mut self,
        sel: &mut Sel,
        mut menu: wire::RoomMenu,
        filters: Vec<wire::RoomMenuSection>,
        ui: &Ui,
    ) -> Self {
        let searching = !ui.search_term().trim().is_empty();
        if ui.selecting() || searching {
            for section in menu.sections.iter().chain(&filters) {
                sel.retire_menu_items(&section.items);
            }
            if ui.selecting() {
                return self;
            }
        }
        if !ui.has_rows() {
            if searching || (menu.sections.is_empty() && filters.is_empty()) {
                if searching && ui.filtering() {
                    self.header().subtitle =
                        crate::strings::shared::search_all_items(crate::strings::Locale::En);
                }
                return self;
            }
            return self.filter(sel, menu, filters, ui);
        }
        let mut select = super::blocks::menu_item(
            sel,
            "filter/select",
            &crate::strings::shared::menu_select(crate::strings::Locale::En),
            Handler::SelectMode(true),
        );
        let mut rows = menu.sections.iter().flat_map(|section| &section.items);
        if !menu.sections.is_empty() && rows.all(|row| !row.icon.is_empty()) {
            select = super::blocks::iconed_item(select, "CheckCircle");
        }
        if searching {
            // Search spans the app. Keep selection available and restore the list controls on close.
            let accessibility_label = select.label.clone();
            menu.sections = vec![super::blocks::menu_section("", vec![select])];
            let header = self.header();
            header.filter = Some(wire::RoomFilterMenu {
                accessibility_label,
                menu: Some(menu),
                ..wire::RoomFilterMenu::default()
            });
            if ui.filtering() {
                header.subtitle =
                    crate::strings::shared::search_all_items(crate::strings::Locale::En);
            }
            return self;
        }
        self.funnel(sel, menu, filters, ui, Some(select))
    }

    #[must_use]
    pub fn band(mut self, band: wire::RoomBand) -> Self {
        self.0.band = Some(band);
        self
    }

    #[must_use]
    pub fn status(
        mut self,
        sel: &mut Sel,
        sentence: &str,
        undo_label: &str,
        refused: bool,
    ) -> Self {
        self.0.status_line = Some(wire::RoomStatusLine {
            sentence: sentence.to_owned(),
            action_label: undo_label.to_owned(),
            action_selector_id: if undo_label.is_empty() {
                String::new()
            } else {
                sel.on("status/undo", Handler::Undo)
            },
            refused,
            seq: 0,
            kind: if refused {
                wire::StatusKind::Unspecified.into()
            } else {
                wire::StatusKind::Done.into()
            },
        });
        self
    }

    #[must_use]
    pub fn search(mut self, sel: &mut Sel, ui: &Ui, placeholder: &str) -> Self {
        self.0.search = Some(search_slot(sel, ui, placeholder));
        self
    }

    /// The selection bar: the verbs valid for the whole target set.
    #[must_use]
    pub fn selection(
        mut self,
        sel: &mut Sel,
        ui: &Ui,
        label: &str,
        actions: Vec<wire::RoomMenuItem>,
    ) -> Self {
        self.0.selection = Some(if ui.selecting() {
            super::selecting::header(self.header(), sel, ui, label, actions)
        } else {
            wire::RoomSelection::default()
        });
        self
    }

    #[must_use]
    pub fn secure(mut self) -> Self {
        self.0.secure = true;
        self
    }

    #[must_use]
    pub fn loading(mut self) -> Self {
        self.0.state = Some(wire::room::State::Loading(wire::RoomLoading {}));
        self
    }

    #[must_use]
    pub fn failed(mut self, sel: &mut Sel, sentence: &str, retry_label: &str) -> Self {
        self.0.state = Some(wire::room::State::Failed(wire::RoomFailed {
            sentence: super::unread::sentence(&self.0.key, sentence),
            retry_label: retry_label.to_owned(),
            retry_selector_id: sel.on("retry", Handler::Tag("retry".to_owned())),
        }));
        self
    }

    #[must_use]
    pub fn ready(mut self, blocks: Vec<wire::RoomBlock>) -> Self {
        let trash = blocks
            .iter()
            .any(|block| matches!(block.kind, Some(wire::room_block::Kind::Trash(_))));
        if trash {
            self.header().subtitle = crate::strings::shared::trash_kept(crate::strings::Locale::En);
        }
        self.0.state = Some(wire::room::State::Ready(wire::RoomReady { blocks }));
        self
    }

    #[must_use]
    pub fn build(mut self) -> wire::Room {
        if self.0.selection.as_ref().is_some_and(|bar| bar.on) {
            let header = self.header();
            header.subtitle.clear();
            header.subtitle_clear_selector_id.clear();
        } else if self
            .0
            .search
            .as_ref()
            .is_some_and(|search| !search.term.trim().is_empty())
        {
            self.header().keys.clear();
        }
        self.0
    }
}

#[must_use]
pub fn tab(sel: &mut Sel, id: &str, label: &str, icon: &str, selected: bool) -> wire::RoomTab {
    wire::RoomTab {
        selector_id: sel.on(id, Handler::Tag(format!("tab:{id}"))),
        label: label.to_owned(),
        icon: icon.to_owned(),
        selected,
    }
}

#[must_use]
pub fn band(
    tabs: Vec<wire::RoomTab>,
    home: Option<Handler>,
    search: Option<Handler>,
    sel: &mut Sel,
) -> wire::RoomBand {
    wire::RoomBand {
        tabs,
        home_selector_id: home.map(|h| sel.on("band/home", h)).unwrap_or_default(),
        search_selector_id: search.map(|h| sel.on("band/search", h)).unwrap_or_default(),
        ..wire::RoomBand::default()
    }
}

/// The menu's first `count` sections are its filters, which go to the Filter sheet.
#[must_use]
pub fn split_filters(
    mut menu: wire::RoomMenu,
    count: usize,
) -> (wire::RoomMenu, Vec<wire::RoomMenuSection>) {
    let filters = menu
        .sections
        .drain(..count.min(menu.sections.len()))
        .collect();
    (menu, filters)
}

fn active_labels(items: &[wire::RoomMenuItem], ui: &Ui, labels: &mut Vec<String>) {
    for item in items {
        if item.checked && ui.is_filtered(&item.selector_id) {
            labels.push(item.label.clone());
        }
        active_labels(&item.submenu, ui, labels);
    }
}

/// The longest parent name drawn beside a back chevron, in characters ("Design review" on the
/// Earlier versions board).
pub const BACK_SHOWN_MAX: usize = 13;

/// "‹ Notes" while the parent's name is short; its first word once the name would crowd the top row
/// ("Passport scan.pdf" reads "‹ Passport"); the chevron alone when even that is long.
#[must_use]
pub(super) fn back_shown(label: &str) -> String {
    let fits = |text: &str| text.chars().count() <= BACK_SHOWN_MAX;
    if fits(label) {
        return label.to_owned();
    }
    match label.split_whitespace().next() {
        Some(word) if fits(word) => word.to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod back_shown_tests {
    use super::*;

    #[test]
    fn a_short_name_is_shown_whole_a_long_one_by_its_first_word() {
        assert_eq!(back_shown("Design review"), "Design review");
        assert_eq!(back_shown("Passport scan.pdf"), "Passport");
        assert_eq!(back_shown("Pay electricity bill"), "Pay");
        assert_eq!(back_shown("Lunch with Ada"), "Lunch");
    }

    #[test]
    fn a_name_with_no_short_first_word_leaves_the_chevron_alone() {
        assert_eq!(back_shown("Supercalifragilistic notes"), "");
        assert_eq!(back_shown(""), "");
    }
}

#[cfg(test)]
mod status_kind_tests {
    use super::*;
    use crate::room::selector::Sel;

    fn kind(sentence: &str, undo: &str, refused: bool) -> wire::StatusKind {
        let mut sel = Sel::new();
        let frame = room(wire::RoomKind::PushedPage, "k").status(&mut sel, sentence, undo, refused);
        frame.0.status_line.expect("a line").kind()
    }

    #[test]
    fn a_confirmation_fades_with_or_without_undo_and_a_refusal_stays() {
        assert_eq!(kind("Note pinned", "Undo", false), wire::StatusKind::Done);
        assert_eq!(kind("Saved", "", false), wire::StatusKind::Done);
        assert_eq!(kind("Not allowed", "", true), wire::StatusKind::Unspecified);
        assert_eq!(
            kind("Not allowed", "Undo", true),
            wire::StatusKind::Unspecified
        );
    }
}

#[cfg(test)]
mod funnel_tests {
    use super::*;
    use crate::room::blocks;
    use crate::room::selector::Sel;

    fn funnel(ui: &Ui, sort: bool) -> wire::RoomFilterMenu {
        let mut sel = Sel::new();
        let mut starred = blocks::menu_item(
            &mut sel,
            "filter/starred",
            "Starred",
            Handler::Filter("filter/starred".to_owned()),
        );
        starred.checked = ui.is_filtered("filter/starred");
        let sorts = if sort {
            let newest =
                blocks::menu_item(&mut sel, "sort/new", "Newest", Handler::Tag("s".into()));
            vec![blocks::menu_section("Sort", vec![newest])]
        } else {
            Vec::new()
        };
        let menu = blocks::menu("app-filter-menu", sorts, &mut sel);
        let filters = vec![blocks::menu_section("Show", vec![starred])];
        let frame = room(wire::RoomKind::AppPlace, "k").filter_select(&mut sel, menu, filters, ui);
        frame.0.header.and_then(|h| h.filter).expect("a funnel")
    }

    fn labels(menu: &wire::RoomMenu) -> Vec<&str> {
        menu.sections
            .iter()
            .flat_map(|s| s.items.iter().map(|i| i.label.as_str()))
            .collect()
    }

    #[test]
    fn searching_announces_only_the_action_left_in_the_menu() {
        let mut ui = Ui::default();
        ui.set_term("book");
        ui.list(["row".into()]);
        assert_eq!(funnel(&ui, true).accessibility_label, "Select");
    }

    #[test]
    fn headings_name_the_menu_even_without_a_filter_sheet() {
        for select in [false, true] {
            let mut sel = Sel::new();
            let view = blocks::menu_item(&mut sel, "view/month", "Month", Handler::Tag("m".into()));
            let menu = blocks::menu(
                "view",
                vec![blocks::menu_section("Calendar view", vec![view])],
                &mut sel,
            );
            let frame = room(wire::RoomKind::AppPlace, "k");
            let mut ui = Ui::default();
            ui.list(["row".into()]);
            let frame = if select {
                frame.filter_select(&mut sel, menu, vec![], &ui)
            } else {
                frame.filter(&mut sel, menu, vec![], &ui)
            };
            let funnel = frame.0.header.and_then(|h| h.filter).expect("a menu");
            assert_eq!(
                funnel.accessibility_label,
                if select {
                    "Select, Calendar view"
                } else {
                    "Calendar view"
                }
            );
        }
    }

    #[test]
    fn the_menu_keeps_select_and_sort_and_the_filters_go_to_their_sheet() {
        let mut ui = Ui::default();
        let empty = funnel(&ui, true);
        assert_eq!(empty.accessibility_label, "Filter, Sort");
        assert_eq!(
            labels(&empty.menu.expect("keep list controls")),
            ["Filter", "Newest"]
        );
        ui.list(["row".into()]);
        let funnel = funnel(&ui, true);
        assert_eq!(funnel.accessibility_label, "Select, Filter, Sort");
        let menu = funnel.menu.expect("a menu");
        assert_eq!(labels(&menu), ["Select", "Filter", "Newest"]);
        assert!(menu.sections[1].items[0].opens_filters);
        let sheet = funnel.filters.expect("a sheet");
        assert!(sheet.sheet);
        assert_eq!(labels(&sheet), ["Starred"]);
    }

    #[test]
    fn a_filter_on_names_itself_on_the_filter_item_and_heads_the_sheet_with_clear() {
        let mut ui = Ui::default();
        ui.toggle_filter("filter/starred");
        let empty = funnel(&ui, false);
        assert_eq!(empty.accessibility_label, "Filter");
        assert_eq!(empty.chip.expect("keep clear on empty").label, "Starred");
        ui.list(["row".into()]);
        let funnel = funnel(&ui, false);
        assert_eq!(funnel.accessibility_label, "Select, Filter");
        assert!(funnel.filtering);
        let menu = funnel.menu.expect("a menu");
        assert_eq!(menu.sections[1].items[0].secondary, "Starred");
        let sheet = funnel.filters.expect("a sheet");
        assert_eq!(labels(&sheet), ["Clear filters", "Starred"]);
        assert_eq!(funnel.chip.expect("a chip").label, "Starred");
    }

    #[test]
    fn a_kept_filter_and_the_pages_own_share_one_clear_and_one_chip() {
        let mut ui = Ui::default();
        ui.toggle_filter("filter/starred");
        let mut sel = Sel::new();
        let menu = blocks::menu("filter-menu", Vec::new(), &mut sel);
        let mut item =
            blocks::menu_item(&mut sel, "filter/starred", "Starred", Handler::FilterClear);
        item.checked = true;
        let filters = vec![blocks::menu_section("Show", vec![item])];
        let frame = room(wire::RoomKind::AppPlace, "k")
            .filter(&mut sel, menu, filters, &ui)
            .kept_filter(&mut sel, "Completed", "view:clear");
        let funnel = frame.0.header.and_then(|h| h.filter).expect("a funnel");
        assert_eq!(funnel.chip.expect("a chip").label, "Starred · Completed");
        let map = sel.finish().expect("one claim each");
        assert_eq!(
            map.get("filter/clear"),
            Some(&Handler::ClearKept("view:clear".to_owned()))
        );
    }

    #[test]
    fn a_funnel_with_only_filters_has_an_empty_menu_so_it_opens_the_sheet() {
        let mut sel = Sel::new();
        let menu = blocks::menu("photos-filter-menu", Vec::new(), &mut sel);
        let item = blocks::menu_item(&mut sel, "filter/starred", "Starred", Handler::FilterClear);
        let filters = vec![blocks::menu_section("Show", vec![item])];
        let frame =
            room(wire::RoomKind::AppPlace, "k").filter(&mut sel, menu, filters, &Ui::default());
        let funnel = frame.0.header.and_then(|h| h.filter).expect("a funnel");
        assert!(
            funnel
                .menu
                .expect("the menu keeps its id")
                .sections
                .is_empty()
        );
        assert!(funnel.filters.is_some());
        assert_eq!(funnel.accessibility_label, "Filter");
    }
}
