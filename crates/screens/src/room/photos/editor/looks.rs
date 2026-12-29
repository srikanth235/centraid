//! Adjust, Auto-fix and Filters.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;

use super::super::super::blocks;
use super::super::super::screen::{Input, Outcome};
use super::super::super::selector::{Handler, Sel};
use super::super::EN;
use super::super::edit::Plan;
use super::super::edit::auto::{self, Fix};
use super::super::edit::colour::{self, Filter, Slide, Sliders};
use super::super::edit::{Adjust, Look};
use super::signed;
use crate::strings::photo_editor as words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Auto,
    Slide(Slide),
}

pub(super) struct Looks {
    panel: Panel,
    /// Auto-fix was tapped and the phone has not counted the photo's brightness yet.
    waiting: bool,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            panel: Panel::Slide(Slide::Brightness),
            waiting: false,
        }
    }
}

fn slide_name(slide: Slide) -> String {
    match slide {
        Slide::Brightness => words::adjust_brightness(EN),
        Slide::Contrast => words::adjust_contrast(EN),
        Slide::Colour => words::adjust_colour(EN),
        Slide::Warmth => words::adjust_warmth(EN),
        Slide::Shadows => words::adjust_shadows(EN),
    }
}

fn slide_icon(slide: Slide) -> &'static str {
    match slide {
        Slide::Brightness => "Sun",
        Slide::Contrast => "Contrast",
        Slide::Colour => "Droplet",
        Slide::Warmth => "Thermometer",
        Slide::Shadows => "Shade",
    }
}

fn filter_name(filter: Filter) -> String {
    match filter {
        Filter::Original => words::filter_original(EN),
        Filter::Vivid => words::filter_vivid(EN),
        Filter::Warm => words::filter_warm(EN),
        Filter::Cool => words::filter_cool(EN),
        Filter::Soft => words::filter_soft(EN),
        Filter::Mono => words::filter_mono(EN),
    }
}

fn slider(sel: &mut Sel, id: &str, tag: &str, slider: wire::RoomPhotoSlider) -> wire::RoomBlock {
    blocks::photo_crop(wire::RoomPhotoCrop {
        selector_id: blocks::canvas(sel, id, tag),
        slider_only: true,
        slider: Some(slider),
        ..Default::default()
    })
}

impl Looks {
    fn panel(&self, adjust: &Adjust) -> Panel {
        match self.panel {
            Panel::Auto if adjust.before_auto.is_none() => Looks::default().panel,
            panel => panel,
        }
    }

    pub(super) fn dress(&self, stage: &mut wire::RoomPhotoCrop, plan: &Plan, comparing: bool) {
        stage.histogram_wanted = self.waiting;
        if plan.adjust.now().before_auto.is_some() && !comparing {
            stage.badge = words::auto_badge(EN);
        }
    }

    /// `auto` is false for a video, whose frames no one brightness count speaks for.
    pub(super) fn adjust(&self, sel: &mut Sel, plan: &Plan, auto: bool) -> Vec<wire::RoomBlock> {
        let adjust = plan.adjust.now();
        let panel = self.panel(adjust);
        let mut keys = Vec::new();
        if auto {
            keys.push(wire::RoomAction {
                primary: panel == Panel::Auto,
                ..blocks::action(
                    sel,
                    "edit/adjust/auto",
                    &words::adjust_auto(EN),
                    "Wand",
                    Handler::Tag("auto".to_owned()),
                )
            });
        }
        for slide in Slide::ALL {
            let value = adjust.sliders.get(slide);
            keys.push(wire::RoomAction {
                primary: panel == Panel::Slide(slide),
                value: if value == 0 {
                    String::new()
                } else {
                    signed(value.into())
                },
                ..blocks::action(
                    sel,
                    &format!("edit/adjust/{}", slide.id()),
                    &slide_name(slide),
                    slide_icon(slide),
                    Handler::Tag(format!("adjust:{}", slide.id())),
                )
            });
        }
        let card = match panel {
            Panel::Auto => blocks::still_row(sel, "edit/auto", &words::auto_title(EN))
                .meta(&words::auto_body(EN))
                .trailing_key(
                    sel,
                    "edit/auto-off",
                    &words::auto_off(EN),
                    Handler::Tag("auto:off".to_owned()),
                )
                .boxed("card")
                .into_block(),
            Panel::Slide(slide) => {
                let value = adjust.sliders.get(slide);
                slider(
                    sel,
                    "edit/slider",
                    &format!("slide:{}", slide.id()),
                    wire::RoomPhotoSlider {
                        label: slide_name(slide),
                        value_label: signed(value.into()),
                        value,
                        least: -Sliders::MOST,
                        most: Sliders::MOST,
                        neutral: 0,
                    },
                )
            }
        };
        vec![blocks::round_actions(keys), card]
    }

    pub(super) fn filters(
        &self,
        sel: &mut Sel,
        plan: &Plan,
        photo: &reads::PhotoDetail,
    ) -> Vec<wire::RoomBlock> {
        let look = plan.look.now();
        let sliders = plan.adjust.now().sliders;
        let options = Filter::ALL
            .into_iter()
            .map(|filter| wire::RoomOption {
                colours: Some(colour::colours(sliders, filter, Look::FULL)),
                ..blocks::option(filter.id(), &filter_name(filter), look.filter == filter)
            })
            .collect();
        let mut out = vec![blocks::choice_block(wire::RoomChoice {
            mark: Some(blocks::thumb_mark(&photo.id, &photo.title, "photos")),
            label_hidden: true,
            ..blocks::choice(
                sel,
                "edit/filter",
                &words::edit_filters(EN),
                wire::RoomChoiceStyle::Looks,
                false,
                options,
                "filter",
            )
        })];
        if look.filter != Filter::Original {
            out.push(slider(
                sel,
                "edit/strength",
                "strength",
                wire::RoomPhotoSlider {
                    label: words::filter_strength(EN),
                    value_label: look.strength.to_string(),
                    value: look.strength,
                    least: 0,
                    most: Look::FULL,
                    neutral: 0,
                },
            ));
        }
        out
    }

    fn fix(&mut self, plan: &mut Plan, counts: &[u32]) -> Outcome {
        self.waiting = false;
        match auto::fix(counts) {
            Fix::Unread => Outcome::refuse(&words::auto_unread(EN)),
            Fix::Good => Outcome::say(&words::auto_nothing(EN)),
            Fix::Set(sliders) => {
                plan.adjust.change(|adjust| {
                    *adjust = Adjust {
                        sliders,
                        before_auto: Some(adjust.sliders),
                    };
                });
                self.panel = Panel::Auto;
                Outcome::default()
            }
        }
    }

    pub(super) fn on(&mut self, plan: &mut Plan, tag: &str, input: &Input) -> Option<Outcome> {
        use wire::room_canvas_event::Kind as Canvas;
        match (tag, input) {
            (_, Input::Canvas(Canvas::PhotoHistogram(sent))) if self.waiting => {
                return Some(self.fix(plan, &sent.counts));
            }
            (_, Input::Canvas(Canvas::PhotoHistogram(_))) => {}
            ("auto", _) if plan.adjust.now().before_auto.is_some() => self.panel = Panel::Auto,
            ("auto", _) => self.waiting = true,
            ("auto:off", _) => {
                plan.adjust.change(|adjust| {
                    if let Some(before) = adjust.before_auto.take() {
                        adjust.sliders = before;
                    }
                });
                self.panel = Looks::default().panel;
            }
            ("filter", Input::Option(id)) => {
                if let Some(filter) = Filter::of(id).filter(|id| *id != plan.look.now().filter) {
                    plan.look.change(|look| {
                        *look = Look {
                            filter,
                            strength: Look::FULL,
                        };
                    });
                }
            }
            ("strength", Input::Canvas(Canvas::PhotoSlid(slid))) => {
                plan.look.moving(tag, |look| {
                    look.strength = slid.value.clamp(0, Look::FULL);
                });
                if !slid.moving {
                    plan.look.settle();
                }
            }
            _ => {
                if let Some(slide) = tag.strip_prefix("adjust:").and_then(Slide::of) {
                    self.panel = Panel::Slide(slide);
                } else if let Some(slide) = tag.strip_prefix("slide:").and_then(Slide::of)
                    && let Input::Canvas(Canvas::PhotoSlid(slid)) = input
                {
                    plan.adjust.moving(tag, |adjust| {
                        adjust.sliders.set(slide, slid.value.into());
                    });
                    if !slid.moving {
                        plan.adjust.settle();
                    }
                } else {
                    return None;
                }
            }
        }
        Some(Outcome::default())
    }
}
