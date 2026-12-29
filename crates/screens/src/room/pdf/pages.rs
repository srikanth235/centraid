//! The pages of one PDF, in the order they will be saved in.

use std::collections::BTreeSet;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::cards::PageSource;
use centraid_vault::pdf::{Change, Source};
use serde_json::json;

use super::super::blocks;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Act, Handler, Sel};
use super::super::ui::Ui;
use super::combine::Piece;
use super::{MAX_FILES, Open, name_of, pick, shut_page, thumb, words};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;

#[derive(Clone, PartialEq)]
struct Leaf {
    key: u32,
    /// The file it comes from; `None` is the document itself.
    from: Option<Arc<PageSource>>,
    page: u32,
    quarters: u32,
}

#[derive(Clone, Default, PartialEq)]
struct Order {
    leaves: Vec<Leaf>,
    picked: BTreeSet<u32>,
}

pub(super) struct Pages {
    id: String,
    open: Option<Open>,
    first: Vec<Leaf>,
    order: Order,
    past: Vec<Order>,
    next: u32,
    asked: Option<String>,
}

/// The fewest places that keep their order, so the rest are what moves.
fn standing(places: &[usize]) -> Vec<bool> {
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; places.len()];
    for (at, place) in places.iter().enumerate() {
        let rank = ends.partition_point(|&end| places[end] < *place);
        before[at] = rank.checked_sub(1).map(|under| ends[under]);
        if rank == ends.len() {
            ends.push(at);
        } else {
            ends[rank] = at;
        }
    }
    let mut kept = vec![false; places.len()];
    let mut next = ends.last().copied();
    while let Some(at) = next {
        kept[at] = true;
        next = before[at];
    }
    kept
}

fn one_based(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)
}

/// Runs of pages from one file, in order.
fn sources<'a>(own: &Open, leaves: impl IntoIterator<Item = &'a Leaf>) -> Vec<Source> {
    let mut runs: Vec<Source> = Vec::new();
    for leaf in leaves {
        let file = leaf.from.as_deref().unwrap_or(&own.file);
        let rev = leaf.from.as_ref().map_or(own.form.rev, |file| file.rev);
        let pages = super::is_pdf(&file.media_type).then(|| vec![leaf.page]);
        match runs.last_mut() {
            Some(run) if run.id == file.id && run.pages.is_some() => {
                run.pages.iter_mut().for_each(|kept| kept.push(leaf.page));
            }
            _ => runs.push(Source {
                id: file.id.clone(),
                expected_rev: rev,
                pages,
            }),
        }
    }
    runs
}

/// The changes that turn the document as it is into `leaves`: what comes in goes last, then what
/// leaves goes, then the pages that are out of order move, then the turned ones turn.
fn plan(own: &Open, leaves: &[Leaf]) -> Vec<Change> {
    let count = own.form.pages.len();
    let new: Vec<&Leaf> = leaves.iter().filter(|leaf| leaf.from.is_some()).collect();
    let mut changes = Vec::new();
    let mut at = one_based(count);
    for source in sources(own, new.iter().copied()) {
        let brings = source.pages.as_ref().map_or(1, Vec::len);
        changes.push(Change::Insert { at, source });
        at = at.saturating_add(u32::try_from(brings).unwrap_or(u32::MAX));
    }
    let kept: BTreeSet<u32> = leaves
        .iter()
        .filter(|leaf| leaf.from.is_none())
        .map(|leaf| leaf.page)
        .collect();
    changes.extend(
        (1..=u32::try_from(count).unwrap_or(u32::MAX))
            .rev()
            .filter(|page| !kept.contains(page))
            .map(|page| Change::Remove { page }),
    );
    let mut stands: Vec<u32> = kept
        .iter()
        .filter_map(|page| {
            let leaf = leaves
                .iter()
                .find(|leaf| leaf.from.is_none() && leaf.page == *page)?;
            Some(leaf.key)
        })
        .chain(new.iter().map(|leaf| leaf.key))
        .collect();
    let places: Vec<usize> = leaves
        .iter()
        .map(|leaf| {
            stands
                .iter()
                .position(|key| *key == leaf.key)
                .unwrap_or_default()
        })
        .collect();
    let still = standing(&places);
    for (index, leaf) in leaves.iter().enumerate() {
        if still[index] {
            continue;
        }
        let from = stands
            .iter()
            .position(|key| *key == leaf.key)
            .unwrap_or_default();
        stands.remove(from);
        let to = index
            .checked_sub(1)
            .and_then(|before| stands.iter().position(|key| *key == leaves[before].key))
            .map_or(0, |before| before + 1);
        stands.insert(to, leaf.key);
        if from != to {
            changes.push(Change::Move {
                page: one_based(from),
                to: one_based(to),
            });
        }
    }
    changes.extend(
        leaves
            .iter()
            .enumerate()
            .filter(|(_, leaf)| leaf.quarters > 0)
            .map(|(index, leaf)| Change::Turn {
                page: one_based(index),
                degrees: i32::try_from(leaf.quarters * 90).unwrap_or_default(),
            }),
    );
    changes
}

fn tool(
    tag: &'static str,
    icon: &'static str,
    label: String,
    enabled: bool,
) -> (&'static str, &'static str, String, bool, bool, Handler) {
    let id = match tag {
        "turn" => "pages/tool/turn",
        "copy" => "pages/tool/copy",
        _ => "pages/tool/remove",
    };
    (
        id,
        icon,
        label,
        false,
        enabled,
        Handler::Tag(tag.to_owned()),
    )
}

impl Pages {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            open: None,
            first: Vec::new(),
            order: Order::default(),
            past: Vec::new(),
            next: 0,
            asked: None,
        }
    }

    fn edited(&self) -> bool {
        self.order.leaves != self.first
    }

    fn fresh_key(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    fn lay_out(&mut self) {
        let count = self.open.as_ref().map_or(0, |open| open.form.pages.len());
        self.order = Order::default();
        for index in 0..count {
            let key = self.fresh_key();
            self.order.leaves.push(Leaf {
                key,
                from: None,
                page: one_based(index),
                quarters: 0,
            });
        }
        self.first.clone_from(&self.order.leaves);
        self.past.clear();
    }

    /// Runs `change`, and keeps the order before it for the header's Undo when it did something.
    fn change(&mut self, change: impl FnOnce(&mut Order)) {
        let before = self.order.clone();
        change(&mut self.order);
        if self.order.leaves != before.leaves {
            self.past.push(before);
        }
    }

    fn insert(&mut self, b: &mut Build<'_>) -> Option<String> {
        let id = self.asked.take()?;
        let piece = match Piece::load(b, &[id]) {
            Ok(pieces) => pieces.into_iter().next(),
            Err(sentence) => return Some(sentence),
        };
        let Some(piece) = piece else {
            return Some(words::not_found(EN));
        };
        let pages = match piece.pages {
            Ok(pages) => pages,
            Err(sentence) => return Some(sentence),
        };
        let file = Arc::new(piece.file);
        let new: Vec<Leaf> = (0..pages)
            .map(|index| Leaf {
                key: self.fresh_key(),
                from: Some(file.clone()),
                page: one_based(index),
                quarters: 0,
            })
            .collect();
        self.change(|order| {
            let at = order
                .leaves
                .iter()
                .rposition(|leaf| order.picked.contains(&leaf.key))
                .map_or(order.leaves.len(), |last| last + 1);
            order.picked = new.iter().map(|leaf| leaf.key).collect();
            order.leaves.splice(at..at, new);
        });
        None
    }

    fn shift(&mut self, keys: &BTreeSet<u32>, earlier: bool) {
        self.change(|order| {
            let leaves = &mut order.leaves;
            if !earlier {
                leaves.reverse();
            }
            for at in 1..leaves.len() {
                if keys.contains(&leaves[at].key) && !keys.contains(&leaves[at - 1].key) {
                    leaves.swap(at, at - 1);
                }
            }
            if !earlier {
                leaves.reverse();
            }
        });
    }

    fn drop_before(&mut self, key: u32, stands_before: &str) {
        let before = stands_before
            .strip_prefix("page/")
            .and_then(|key| key.parse::<u32>().ok());
        self.change(|order| {
            let Some(from) = order.leaves.iter().position(|leaf| leaf.key == key) else {
                return;
            };
            let leaf = order.leaves.remove(from);
            let to = before
                .and_then(|key| order.leaves.iter().position(|leaf| leaf.key == key))
                .unwrap_or(order.leaves.len());
            order.leaves.insert(to, leaf);
        });
    }

    /// What a drag does, as keys, and Undo for what was changed in the room.
    fn move_bar(&self, sel: &mut Sel, some: bool) -> wire::RoomFloatBar {
        let mut key = |id: &str, icon: &str, label: &str, tag: &str| {
            blocks::action(sel, id, label, icon, Handler::Tag(tag.to_owned()))
        };
        let mut bar = wire::RoomFloatBar::default();
        if some {
            bar.before = vec![key(
                "pages/earlier",
                "ArrowLeft",
                &words::move_earlier(EN),
                "earlier",
            )];
            bar.label = words::move_label(EN);
            bar.keys = vec![key(
                "pages/later",
                "ArrowRight",
                &words::move_later(EN),
                "later",
            )];
        }
        if !self.past.is_empty() {
            bar.keys
                .push(key("pages/undo", "Undo", &shared::undo_label(EN), "undo"));
        }
        bar
    }

    fn copy_out(&mut self, e: &Event<'_>) -> Outcome {
        let Some(open) = &self.open else {
            return Outcome::default();
        };
        let picked: Vec<(usize, &Leaf)> = self
            .order
            .leaves
            .iter()
            .enumerate()
            .filter(|(_, leaf)| self.order.picked.contains(&leaf.key))
            .collect();
        if picked.iter().any(|(_, leaf)| leaf.quarters > 0) {
            return Outcome::refuse(&words::copy_turned(EN));
        }
        let sources = sources(open, picked.iter().map(|(_, leaf)| *leaf));
        if sources.len() > MAX_FILES {
            return Outcome::refuse(&words::too_many_files(EN));
        }
        let title = match picked.as_slice() {
            [(index, _)] => fill(
                &words::copied_page(EN),
                &[
                    ("title", name_of(&open.file)),
                    ("n", &one_based(*index).to_string()),
                ],
            ),
            _ => fill(
                &words::copied_pages(EN),
                &[
                    ("title", name_of(&open.file)),
                    ("pages", &words::pages(EN, picked.len() as u64)),
                ],
            ),
        };
        let act = Act::new(
            "document.create_pdf",
            json!({
                "id": super::super::mint_uuid_v7(e.door.now_ms()),
                "title": title,
                "folder_id": open.file.parent_id,
                "sources": sources,
            }),
        );
        match e.door.act(&act) {
            Ok(done) => {
                self.order.picked.clear();
                Outcome::done(&done.sentence, done.undo)
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn place_of(&self, key: u32) -> Outcome {
        self.order
            .leaves
            .iter()
            .position(|leaf| leaf.key == key)
            .map_or_else(Outcome::default, |index| {
                Outcome::say(&fill(
                    &words::page_place(EN),
                    &[("n", &one_based(index).to_string())],
                ))
            })
    }

    fn tile(&self, b: &mut Build<'_>, open: &Open, index: usize) -> wire::RoomPdfPageTile {
        let leaf = &self.order.leaves[index];
        let key = leaf.key;
        let number = one_based(index).to_string();
        let file = leaf.from.as_deref().unwrap_or(&open.file);
        let mut said = if leaf.from.is_some() {
            fill(
                &words::page_from(EN),
                &[("n", &number), ("title", name_of(file))],
            )
        } else {
            fill(&words::page_n(EN), &[("n", &number)])
        };
        if leaf.quarters > 0 {
            said = fill(&words::page_turned(EN), &[("page", &said)]);
        }
        let mut moves = Vec::new();
        for (way, label, can) in [
            ("earlier", words::move_earlier(EN), index > 0),
            (
                "later",
                words::move_later(EN),
                index + 1 < self.order.leaves.len(),
            ),
        ] {
            if can {
                moves.push(blocks::action(
                    &mut b.sel,
                    &format!("page/{key}/{way}"),
                    &label,
                    "",
                    Handler::Tag(format!("{way}:{key}")),
                ));
            }
        }
        wire::RoomPdfPageTile {
            selector_id: b
                .sel
                .on(format!("page/{key}"), Handler::Tag(format!("pick:{key}"))),
            file: Some(thumb(file, said)),
            page: leaf.page,
            quarters: leaf.quarters,
            picked: self.order.picked.contains(&key),
            label: number,
            move_selector_id: b.sel.on(
                format!("page/{key}/move"),
                Handler::Tag(format!("move:{key}")),
            ),
            moves,
        }
    }
}

impl RoomScreen for Pages {
    fn key(&self) -> String {
        super::route(&self.id, "pages")
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let busy = !self.past.is_empty() || self.asked.is_some();
        match Open::keep(b, &self.id, &mut self.open, busy) {
            Ok(true) => self.lay_out(),
            Ok(false) => {}
            Err(shut) => return shut_page(b, &self.key(), &self.id, &shut),
        }
        let refused = self.insert(b);
        let open = self.open.as_ref().expect("the document is open");
        let picked = self.order.picked.len();
        let some = picked > 0;
        let tiles = (0..self.order.leaves.len())
            .map(|index| self.tile(b, open, index))
            .collect();
        let grid = blocks::block(wire::room_block::Kind::PdfPages(wire::RoomPdfPages {
            pages: tiles,
            add: Some(blocks::action(
                &mut b.sel,
                "pages/add",
                &words::add_pages(EN),
                "Plus",
                Handler::Open(pick::SOURCES.to_owned()),
            )),
            caption: refused.unwrap_or_else(|| words::pages_hint(EN)),
        }));
        let subtitle = if some {
            words::pages_picked(EN, picked as u64)
        } else {
            words::pages(EN, self.order.leaves.len() as u64)
        };
        let tools = vec![
            tool("turn", "Refresh", words::turn(EN), some),
            tool("copy", "Copy", words::copy_out(EN), some),
            (
                "pages/tool/add",
                "Plus",
                words::add(EN),
                false,
                true,
                Handler::Open(pick::SOURCES.to_owned()),
            ),
            tool("remove", "Trash", words::remove(EN), some),
        ];
        let mut page = room(wire::RoomKind::Editor, &self.key())
            .title(name_of(&open.file))
            .subtitle(&subtitle)
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        page = page
            .verb(
                &mut b.sel,
                &shared::kit_save(EN),
                self.edited(),
                Handler::Tag("save".to_owned()),
            )
            .tool_bar(&mut b.sel, tools)
            .ready(vec![grid]);
        if some || !self.past.is_empty() {
            page = page.float_bar(self.move_bar(&mut b.sel, some));
        }
        page.build()
    }

    fn unsaved(&self, _: &Ui) -> bool {
        self.edited()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let picked = self.order.picked.clone();
        if let Some((verb, key)) = tag.split_once(':')
            && let Ok(key) = key.parse::<u32>()
        {
            match (verb, input) {
                ("pick", _) => {
                    if !self.order.picked.remove(&key) {
                        self.order.picked.insert(key);
                    }
                }
                ("move", Input::Option(before)) => self.drop_before(key, before),
                ("earlier" | "later", _) => {
                    self.shift(&BTreeSet::from([key]), verb == "earlier");
                    return self.place_of(key);
                }
                _ => {}
            }
            return Outcome::default();
        }
        match tag {
            "turn" => self.change(|order| {
                for leaf in &mut order.leaves {
                    if picked.contains(&leaf.key) {
                        leaf.quarters = (leaf.quarters + 1) % 4;
                    }
                }
            }),
            "earlier" | "later" => self.shift(&picked, tag == "earlier"),
            "remove" => {
                if picked.len() >= self.order.leaves.len() {
                    return Outcome::refuse(&words::keep_one(EN));
                }
                self.change(|order| {
                    order.leaves.retain(|leaf| !picked.contains(&leaf.key));
                    order.picked.clear();
                });
            }
            "undo" => {
                if let Some(before) = self.past.pop() {
                    self.order = before;
                }
            }
            "copy" => return self.copy_out(e),
            "save" => {
                if let Some(open) = &self.open {
                    return super::save(e, open, plan(open, &self.order.leaves));
                }
            }
            _ => {}
        }
        Outcome::default()
    }

    fn on_answer(&mut self, _: &dyn super::super::door::Door, answer: &str) {
        self.asked = answer.strip_prefix(pick::SOURCE).map(str::to_owned);
    }
}
