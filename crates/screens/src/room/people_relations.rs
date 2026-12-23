//! Relations: the words People uses for who someone is to someone, and for a catch-up. A tap renames
//! one, and a name another has offers Merge there.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as reads;
use centraid_domain::read::Args;

use super::blocks;
use super::frame::room;
use super::screen::{Build, Event, Input, LastPage, Outcome, RoomScreen};
use super::selector::Handler;
use crate::strings::{Locale, people as words, shared};

const EN: Locale = Locale::En;
pub(super) const RELATIONS: &str = "people/relations";
const KINDS: [&str; 2] = ["relation", "touch_kind"];

pub(super) struct Relations {
    loaded: [usize; 2],
}

impl Default for Relations {
    fn default() -> Self {
        Self {
            loaded: [reads::LABELS.decl.bound; 2],
        }
    }
}

impl RoomScreen for Relations {
    fn key(&self) -> String {
        RELATIONS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, RELATIONS)
            .title(&words::relations_title(EN))
            .back(&mut b.sel, &words::title(EN));
        let mut content = Vec::new();
        for (kind, loaded) in KINDS.into_iter().zip(self.loaded) {
            let args = Args::new().text("kind", kind);
            let found = match b.pages(&reads::LABELS, &args, loaded, LastPage::Keep) {
                Ok(found) => found,
                Err(refused) => {
                    return page
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            if found.rows.is_empty() {
                continue;
            }
            let rows: Vec<wire::RoomBlock> = found
                .rows
                .iter()
                .map(|row| {
                    let shown = blocks::row(
                        &mut b.sel,
                        &format!("kind/{}", row.id),
                        &super::people::capitalised(&row.title),
                        Handler::Open(super::naming::rename_route(&row.id)),
                    );
                    match u64::try_from(row.people) {
                        Ok(people) if people > 0 => shown
                            .trailing(&words::people_count(EN, people), wire::RoomTone::Neutral),
                        _ => shown,
                    }
                    .into_block()
                })
                .collect();
            let heading = if kind == "relation" {
                String::new()
            } else {
                words::catch_ups_heading(EN)
            };
            let id = format!("section/{kind}");
            let mut section = blocks::section(&mut b.sel, &id, &heading).blocks(rows);
            if found.next.is_some() {
                section = section.next_page(&mut b.sel, &format!("{id}/next"));
            }
            content.push(section.into_block());
        }
        content.push(blocks::footnote(&words::relations_note(EN)));
        page.ready(content).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        for (kind, loaded) in KINDS.into_iter().zip(&mut self.loaded) {
            if tag == format!("next:section/{kind}") {
                *loaded = loaded.saturating_add(reads::LABELS.decl.bound);
            }
        }
        Outcome::default()
    }
}
