//! Shared frame slots that each room screen fills.

use centraid_api_proto::core_v1 as wire;

use super::selector::{Handler, Sel};
use super::ui::Ui;

pub struct Frame(wire::Room);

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
    pub fn subtitle(mut self, subtitle: &str) -> Self {
        self.header().subtitle = subtitle.to_owned();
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
            outlined: false,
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
                    },
                )
                .collect(),
        });
        self
    }

    /// Draw the add keys outlined (People).
    #[must_use]
    pub fn outline_add_keys(mut self) -> Self {
        for key in &mut self.header().keys {
            if key.role == wire::RoomKeyRole::Add as i32 {
                key.outlined = true;
            }
        }
        self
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
            outlined: false,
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
            outlined: false,
        });
        self
    }

    /// The funnel: its whole menu, solid when filtering, and "Clear filters" first.
    #[must_use]
    pub fn filter(mut self, sel: &mut Sel, menu: wire::RoomMenu, ui: &Ui) -> Self {
        let filtering = ui.filtering();
        let clear_selector_id = sel.on("filter/clear", Handler::FilterClear);
        let chip = filtering.then(|| {
            let mut labels = Vec::new();
            for section in &menu.sections {
                active_labels(&section.items, ui, &mut labels);
            }
            wire::RoomChip {
                label: labels.join(" · "),
                tone: wire::RoomTone::Unspecified as i32,
                remove_selector_id: clear_selector_id.clone(),
                icon: String::new(),
                selector_id: String::new(),
            }
        });
        self.header().filter = Some(wire::RoomFilterMenu {
            menu: Some(menu),
            filtering,
            clear_selector_id,
            chip: chip.filter(|chip| !chip.label.is_empty()),
            icon: String::new(),
        });
        self
    }

    /// A filter the device keeps (not one of this page's `Ui`): lights the funnel, names itself in
    /// the chip, and puts "Clear filters" first.
    #[must_use]
    pub fn kept_filter(mut self, sel: &mut Sel, label: &str, clear: Handler) -> Self {
        let words = crate::strings::shared::kit_clear_filters(crate::strings::Locale::En);
        let clear_item = super::blocks::menu_item(sel, "filter/clear", &words, clear);
        if let Some(filter) = self.header().filter.as_mut() {
            filter.filtering = true;
            filter.clear_selector_id.clone_from(&clear_item.selector_id);
            filter.chip = Some(wire::RoomChip {
                label: label.to_owned(),
                tone: wire::RoomTone::Unspecified as i32,
                remove_selector_id: clear_item.selector_id.clone(),
                icon: String::new(),
                selector_id: String::new(),
            });
            if let Some(menu) = filter.menu.as_mut() {
                menu.sections
                    .insert(0, super::blocks::menu_section("", vec![clear_item]));
            }
        }
        self
    }

    /// Draws the filter key with `icon` instead of the funnel.
    #[must_use]
    pub fn filter_icon(mut self, icon: &str) -> Self {
        if let Some(filter) = self.header().filter.as_mut() {
            filter.icon = icon.to_owned();
        }
        self
    }

    /// The funnel with "Select" as its first item: an app root has two header keys (the funnel and the
    /// `+`), so a list that is not Photos finds its selection mode here, not on a third key.
    #[must_use]
    pub fn filter_select(self, sel: &mut Sel, mut menu: wire::RoomMenu, ui: &Ui) -> Self {
        let select = super::blocks::menu_item(
            sel,
            "filter/select",
            &crate::strings::shared::menu_select(crate::strings::Locale::En),
            Handler::SelectMode(true),
        );
        menu.sections
            .insert(0, super::blocks::menu_section("", vec![select]));
        self.filter(sel, menu, ui)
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
            icon: String::new(),
            sentence: sentence.to_owned(),
            action_label: undo_label.to_owned(),
            action_selector_id: if undo_label.is_empty() {
                String::new()
            } else {
                sel.on("status/undo", Handler::Undo)
            },
            refused,
            seq: 0,
            kind: if refused || undo_label.is_empty() {
                wire::StatusKind::Unspecified.into()
            } else {
                wire::StatusKind::Done.into()
            },
        });
        self
    }

    #[must_use]
    pub fn search(mut self, sel: &mut Sel, ui: &Ui, placeholder: &str) -> Self {
        let selector_id = sel.on(
            if ui.search_open() {
                ui.search_selector_id()
            } else {
                "search".to_owned()
            },
            if ui.search_open() {
                Handler::SearchTerm
            } else {
                Handler::SearchOpen
            },
        );
        let mut search = wire::RoomSearch {
            open: ui.search_open(),
            selector_id,
            term: ui.search_term().to_owned(),
            accepted_seq: ui.fields.get("search").map_or(0, |field| field.seq()),
            placeholder: placeholder.to_owned(),
            verbatim: true,
            ..wire::RoomSearch::default()
        };
        if ui.search_open() {
            search.close_selector_id = sel.on("search/close", Handler::SearchClose);
        }
        self.0.search = Some(search);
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
        let on = ui.selecting();
        self.0.selection = Some(wire::RoomSelection {
            on,
            label: if on { label.to_owned() } else { String::new() },
            count: u32::try_from(ui.picked_count()).unwrap_or(u32::MAX),
            done_selector_id: if on {
                sel.on("selection/done", Handler::SelectMode(false))
            } else {
                String::new()
            },
            actions: if on { actions } else { Vec::new() },
            more: on.then(|| {
                let all = super::blocks::menu_item(
                    sel,
                    "selection/all",
                    &super::super::strings::shared::selection_select_all(
                        super::super::strings::Locale::En,
                    ),
                    Handler::SelectAll,
                );
                super::blocks::menu(
                    "selection/more",
                    vec![super::blocks::menu_section("", vec![all])],
                    sel,
                )
            }),
            icon_bar: false,
        });
        self
    }

    #[must_use]
    pub fn plain_page(mut self) -> Self {
        self.0.plain_page = true;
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
            sentence: sentence.to_owned(),
            retry_label: retry_label.to_owned(),
            retry_selector_id: sel.on("retry", Handler::Tag("retry".to_owned())),
        }));
        self
    }

    #[must_use]
    pub fn ready(mut self, blocks: Vec<wire::RoomBlock>) -> Self {
        self.0.state = Some(wire::room::State::Ready(wire::RoomReady { blocks }));
        self
    }

    #[must_use]
    pub fn build(self) -> wire::Room {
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

fn active_labels(items: &[wire::RoomMenuItem], ui: &Ui, labels: &mut Vec<String>) {
    for item in items {
        if item.checked && ui.is_filtered(&item.selector_id) {
            labels.push(item.label.clone());
        }
        active_labels(&item.submenu, ui, labels);
    }
}

/// The longest parent name drawn beside a back chevron, in characters (owner, 2026-12-04).
pub const BACK_SHOWN_MAX: usize = 12;

/// "‹ Notes" while the parent's name is short; the chevron alone once it would crowd the top row.
#[must_use]
pub fn back_shown(label: &str) -> String {
    if label.chars().count() <= BACK_SHOWN_MAX {
        label.to_owned()
    } else {
        String::new()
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
    fn a_done_line_with_undo_is_done_and_every_other_line_stays() {
        assert_eq!(kind("Note pinned", "Undo", false), wire::StatusKind::Done);
        assert_eq!(kind("Saved", "", false), wire::StatusKind::Unspecified);
        assert_eq!(kind("Not allowed", "", true), wire::StatusKind::Unspecified);
        assert_eq!(
            kind("Not allowed", "Undo", true),
            wire::StatusKind::Unspecified
        );
    }
}
