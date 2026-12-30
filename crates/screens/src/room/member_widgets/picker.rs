use super::{
    Args, Build, EN, Event, Handler, Input, Outcome, Part, ROOT, RoomScreen, Source, blocks, label,
    room, source, widgets, wire, words,
};
use centraid_vault::commands::widget::MORNING;

pub(super) struct Picker {
    arg: String,
    kind: Option<Source>,
    loaded: usize,
}

impl Picker {
    pub fn new(arg: &str) -> Self {
        Self {
            arg: arg.into(),
            kind: source(arg),
            loaded: 50,
        }
    }
}

fn choose(part: &Part) -> Handler {
    Handler::Tag(format!("choose/{}", serde_json::json!(part)))
}

impl RoomScreen for Picker {
    fn key(&self) -> String {
        format!("{ROOT}/pick/{}", self.arg)
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut rows = Vec::new();
        let mut page =
            room(wire::RoomKind::Sheet, &self.key()).back(&mut b.sel, &words::cancel(EN));
        if let Some(src) = self.kind
            && let Some(kind) = src.kind()
        {
            page = page.title(&label(src));
            match b.reload(
                &widgets::CHOICES,
                &Args::new().text("source", kind.as_str()),
                self.loaded,
            ) {
                Err(err) => return page.failed(&mut b.sel, &err.0, &words::retry(EN)).build(),
                Ok(items) => {
                    for item in items.rows {
                        let title = if item.title.is_empty() {
                            words::unknown(EN)
                        } else {
                            item.title
                        };
                        let key = format!("choose/{}", item.id);
                        rows.push(
                            blocks::row(
                                &mut b.sel,
                                &key,
                                &title,
                                choose(&Part::new(src, Some(item.id))),
                            )
                            .into_block(),
                        );
                    }
                    if items.next.is_some() {
                        rows.push(
                            blocks::row(
                                &mut b.sel,
                                "more",
                                &words::more(EN),
                                Handler::Tag("more".into()),
                            )
                            .into_block(),
                        );
                    }
                    if rows.is_empty() {
                        rows.push(blocks::footnote(&words::refused(EN)));
                    }
                }
            }
        } else {
            page = page.title(&words::pick_part(EN));
            for (i, src) in MORNING
                .into_iter()
                .chain([
                    Source::List,
                    Source::Filter,
                    Source::Note,
                    Source::Person,
                    Source::Goal,
                    Source::Album,
                ])
                .enumerate()
            {
                let handler = src.kind().map_or_else(
                    || choose(&Part::new(src, None)),
                    |kind| Handler::Tag(format!("kind/{}", kind.as_str())),
                );
                rows.push(
                    blocks::row(&mut b.sel, &format!("part/{i}"), &label(src), handler)
                        .chevron()
                        .into_block(),
                );
            }
        }
        page.ready(rows).build()
    }
    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(data) = tag.strip_prefix("choose/") {
            return Outcome::answer(data);
        }
        if let Some(kind) = tag.strip_prefix("kind/") {
            self.kind = source(kind);
        }
        if tag == "more" {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}
