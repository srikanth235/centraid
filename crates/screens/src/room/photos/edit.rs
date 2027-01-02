//! The plan of an edit: one kind for a photo and a video. Nothing is written until Save, and the
//! original never is.

pub(super) mod auto;
pub(super) mod colour;
pub(super) mod cut;
pub(super) mod drawing;
pub(super) mod frame;
pub(super) mod steps;

#[cfg(test)]
mod render;

use centraid_api_proto::core_v1 as wire;
use serde_json::{Value, json};

use colour::{Filter, Slide, Sliders};
use cut::Cut;
use drawing::Drawing;
use frame::{Crop, Ratio, Size};
use steps::Steps;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Adjust {
    pub sliders: Sliders,
    /// The sliders Auto-fix replaced, while it is on.
    pub before_auto: Option<Sliders>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Look {
    pub filter: Filter,
    pub strength: i32,
}

impl Look {
    pub const FULL: i32 = 100;
}

impl Default for Look {
    fn default() -> Self {
        Self {
            filter: Filter::default(),
            strength: Self::FULL,
        }
    }
}

/// What an original is, as far as anyone has said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Original {
    pub size: Option<Size>,
    /// Set on a video; 0 until the length is known.
    pub video: Option<u64>,
    pub high_dynamic_range: bool,
    /// The phone can write no high dynamic range.
    pub standard_range_only: bool,
    pub silent: bool,
    /// A Live Photo, whose edited copy is a still.
    pub live: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Plan {
    pub crop: Steps<Crop>,
    pub adjust: Steps<Adjust>,
    pub look: Steps<Look>,
    pub drawing: Steps<Drawing>,
    pub cut: Steps<Cut>,
}

impl Plan {
    /// Every tool back to where it began, each in one step of its own.
    pub fn reset(&mut self) {
        self.crop.change(|now| *now = Crop::default());
        self.adjust.change(|now| *now = Adjust::default());
        self.look.change(|now| *now = Look::default());
        self.drawing.change(|now| *now = Drawing::default());
        self.cut.change(|now| *now = Cut::default());
    }

    /// Whether any tool holds something a reset would take away.
    pub fn is_set(&self) -> bool {
        *self.crop.now() != Crop::default()
            || *self.adjust.now() != Adjust::default()
            || *self.look.now() != Look::default()
            || *self.drawing.now() != Drawing::default()
            || *self.cut.now() != Cut::default()
    }

    pub fn colours(&self) -> wire::RoomPhotoColours {
        let look = self.look.now();
        colour::colours(self.adjust.now().sliders, look.filter, look.strength)
    }

    /// Whether any frame would look different.
    pub fn redraws(&self, original: &Original) -> bool {
        self.crop.now().changes(original.size)
            || !self.colours().unchanged
            || self.drawing.now().drawn()
    }

    /// Whether what is saved would look or last different from the original.
    pub fn changes(&self, original: &Original) -> bool {
        self.redraws(original)
            || original.video.is_some_and(|length| {
                self.cut.now().shortens(length) || (self.cut.now().muted && !original.silent)
            })
    }

    /// The colours of a high dynamic range video change, and a phone writes those in the standard range.
    pub fn leaves_range(&self, original: &Original) -> bool {
        original.high_dynamic_range && !self.colours().unchanged || self.loses_range(original)
    }

    /// The phone would have to write frames in a range it cannot.
    pub fn loses_range(&self, original: &Original) -> bool {
        original.high_dynamic_range
            && original.standard_range_only
            && (self.redraws(original)
                || original
                    .video
                    .is_some_and(|length| self.cut.now().shortens(length)))
    }

    /// A video's plan, for the phone to keep while it saves in case the app is closed.
    pub fn kept(&self) -> Value {
        let crop = self.crop.now();
        let look = self.look.now();
        json!({
            "v": 1,
            "crop": {
                "ratio": crop.ratio.id(),
                "quarters": crop.quarters,
                "flip": crop.flip,
                "frame": crop.frame,
                "straighten": crop.straighten,
            },
            "sliders": Slide::ALL.map(|slide| self.adjust.now().sliders.get(slide)),
            "filter": look.filter.id(),
            "strength": look.strength,
            "cut": self.cut.now().kept(),
        })
    }

    pub fn of(kept: &Value) -> Option<Self> {
        let crop = &kept["crop"];
        let number = |value: &Value| value.as_i64().and_then(|value| i32::try_from(value).ok());
        let mut plan = Self::default();
        let quarters = u32::try_from(crop["quarters"].as_u64()?).ok()?;
        let frame = serde_json::from_value(crop["frame"].clone()).ok()?;
        let straighten = number(&crop["straighten"])?;
        let flip = crop["flip"].as_bool()?;
        let ratio = Ratio::of(crop["ratio"].as_str()?);
        plan.crop.change(|now| {
            *now = Crop {
                ratio,
                quarters,
                flip,
                frame,
                straighten,
            };
        });
        let sliders = kept["sliders"].as_array()?;
        plan.adjust.change(|now| {
            for (slide, value) in Slide::ALL.into_iter().zip(sliders) {
                now.sliders.set(slide, value.as_i64().unwrap_or(0));
            }
        });
        let look = Look {
            filter: Filter::of(kept["filter"].as_str()?)?,
            strength: number(&kept["strength"])?,
        };
        plan.look.change(|now| *now = look);
        let cut = Cut::of(&kept["cut"])?;
        plan.cut.change(|now| *now = cut);
        Some(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Original = Original {
        size: Some((4000, 3000)),
        video: None,
        high_dynamic_range: false,
        standard_range_only: false,
        silent: false,
        live: false,
    };
    const VIDEO: Original = Original {
        size: Some((1920, 1080)),
        video: Some(60_000),
        high_dynamic_range: true,
        standard_range_only: false,
        silent: false,
        live: false,
    };

    #[test]
    fn only_what_would_look_or_last_different_is_a_change() {
        let mut plan = Plan::default();
        assert!(!plan.changes(&PHOTO) && !plan.changes(&VIDEO));
        plan.look.change(|look| {
            look.filter = Filter::Vivid;
            look.strength = 0;
        });
        assert!(!plan.changes(&PHOTO));
        plan.cut.change(|cut| cut.muted = true);
        assert!(!plan.redraws(&VIDEO) && plan.changes(&VIDEO));
        assert!(!plan.changes(&Original {
            silent: true,
            ..VIDEO
        }));
        plan.look.change(|look| look.strength = 40);
        assert!(plan.redraws(&VIDEO));
    }

    #[test]
    fn the_standard_range_is_said_only_when_the_colours_change() {
        let mut plan = Plan::default();
        plan.crop.change(|crop| crop.quarters = 1);
        plan.cut.change(|cut| cut.drag(1_000, 9_000, 60_000));
        assert!(!plan.leaves_range(&VIDEO));
        plan.adjust
            .change(|adjust| adjust.sliders.set(Slide::Warmth, 5));
        assert!(plan.leaves_range(&VIDEO) && !plan.leaves_range(&PHOTO));
    }

    #[test]
    fn a_reset_can_be_taken_back_in_each_tool() {
        let mut plan = Plan::default();
        plan.crop.change(|crop| crop.flip = true);
        plan.adjust
            .change(|adjust| adjust.sliders.set(Slide::Colour, 30));
        plan.reset();
        assert!(!plan.changes(&PHOTO));
        plan.crop.undo();
        assert!(plan.crop.now().flip);
        assert!(plan.colours().unchanged);
        plan.adjust.undo();
        assert!(!plan.colours().unchanged);
        assert!(!plan.look.can_undo() && !plan.cut.can_undo());
    }

    #[test]
    fn a_kept_plan_reads_back() {
        let mut plan = Plan::default();
        plan.crop.change(|crop| {
            *crop = Crop {
                ratio: Ratio::Square,
                quarters: 3,
                flip: true,
                frame: Some((1, 2, 300, 400)),
                straighten: -4,
            };
        });
        plan.adjust
            .change(|adjust| adjust.sliders.set(Slide::Shadows, -22));
        plan.look.change(|look| {
            *look = Look {
                filter: Filter::Cool,
                strength: 35,
            };
        });
        plan.cut.change(|cut| cut.drag(2_000, 7_000, 60_000));
        let text = plan.kept().to_string();
        let back = Plan::of(&serde_json::from_str(&text).expect("json")).expect("a plan");
        assert_eq!(back.crop.now(), plan.crop.now());
        assert_eq!(back.adjust.now(), plan.adjust.now());
        assert_eq!(back.look.now(), plan.look.now());
        assert_eq!(back.cut.now(), plan.cut.now());
        assert!(Plan::of(&json!({ "crop": {} })).is_none());
    }
}
