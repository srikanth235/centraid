//! The plan of an edit: what each tool of the editor holds. Nothing is written until Save, and the
//! original never is.

pub(super) mod auto;
pub(super) mod colour;
pub(super) mod drawing;
pub(super) mod frame;
pub(super) mod steps;

#[cfg(test)]
mod render;

use centraid_api_proto::core_v1 as wire;

use colour::{Filter, Sliders};
use drawing::Drawing;
use frame::{Crop, Size};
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
}

#[derive(Debug, Clone, Default)]
pub(super) struct Plan {
    pub crop: Steps<Crop>,
    pub adjust: Steps<Adjust>,
    pub look: Steps<Look>,
    pub drawing: Steps<Drawing>,
}

impl Plan {
    /// Every tool back to where it began, each in one step of its own.
    pub fn reset(&mut self) {
        self.crop.change(|now| *now = Crop::default());
        self.adjust.change(|now| *now = Adjust::default());
        self.look.change(|now| *now = Look::default());
        self.drawing.change(|now| *now = Drawing::default());
    }

    pub fn colours(&self) -> wire::RoomPhotoColours {
        let look = self.look.now();
        colour::colours(self.adjust.now().sliders, look.filter, look.strength)
    }

    /// Whether any tool holds something a reset would take away.
    pub fn is_set(&self) -> bool {
        *self.crop.now() != Crop::default()
            || *self.adjust.now() != Adjust::default()
            || *self.look.now() != Look::default()
            || *self.drawing.now() != Drawing::default()
    }

    /// Whether what is saved would look different from the original.
    pub fn changes(&self, original: &Original) -> bool {
        self.crop.now().changes(original.size)
            || !self.colours().unchanged
            || self.drawing.now().drawn()
    }
}

#[cfg(test)]
mod tests {
    use super::colour::Slide;
    use super::*;

    const PHOTO: Original = Original {
        size: Some((4000, 3000)),
    };

    #[test]
    fn only_what_would_look_different_is_a_change() {
        let mut plan = Plan::default();
        assert!(!plan.changes(&PHOTO));
        plan.look.change(|look| {
            look.filter = Filter::Vivid;
            look.strength = 0;
        });
        assert!(!plan.changes(&PHOTO));
        plan.look.change(|look| look.strength = 40);
        assert!(plan.changes(&PHOTO));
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
        assert!(!plan.look.can_undo());
    }
}
