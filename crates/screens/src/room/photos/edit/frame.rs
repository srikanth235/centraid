//! The crop.

use centraid_api_proto::core_v1 as wire;

use super::super::EN;
use crate::strings::photo_editor as words;

/// The smallest side a crop keeps, in thousandths of the turned frame.
const MIN_CROP_MILLI: u32 = 50;
/// The smallest side of a video a phone's encoder takes.
const MIN_VIDEO_SIDE: u32 = 64;
const MAX_STRAIGHTEN: i32 = 15;
/// The most pixels of a photo a phone holds at once; a larger one is made smaller first.
const MAX_PHOTO_PIXELS: u64 = 24_000_000;

/// Upright pixels: width, then height.
pub(in crate::room::photos) type Size = (u32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) enum Ratio {
    #[default]
    Original,
    Square,
    ThreeTwo,
}

impl Ratio {
    pub const ALL: [Self; 3] = [Self::Original, Self::Square, Self::ThreeTwo];

    pub fn of(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|ratio| ratio.id() == id)
            .unwrap_or_default()
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Square => "square",
            Self::ThreeTwo => "three-two",
        }
    }

    fn value(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Square => Some(1.0),
            Self::ThreeTwo => Some(1.5),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Original => words::edit_ratio_original(EN),
            Self::Square => words::edit_ratio_square(EN),
            Self::ThreeTwo => words::edit_ratio_three_two(EN),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) struct Crop {
    pub ratio: Ratio,
    pub quarters: u32,
    pub flip: bool,
    /// The frame the member dragged or pinched to, in thousandths: left, top, width, height.
    pub frame: Option<(u32, u32, u32, u32)>,
    pub straighten: i32,
}

impl Crop {
    pub fn turned(self, (width, height): Size) -> Size {
        if self.quarters % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// A crop the canvas sent, kept inside the turned frame and no smaller than the least side.
    pub fn accept(&mut self, crop: &wire::RoomPhotoCropped, size: Option<Size>, video: bool) {
        let turned = size.map(|size| self.turned(size));
        let least = |side: Option<u32>| match side {
            Some(side) if video && side > 0 => (MIN_VIDEO_SIDE * 1000)
                .div_ceil(side)
                .clamp(MIN_CROP_MILLI, 1000),
            _ => MIN_CROP_MILLI,
        };
        let w = crop
            .crop_w_milli
            .clamp(least(turned.map(|size| size.0)), 1000);
        let h = crop
            .crop_h_milli
            .clamp(least(turned.map(|size| size.1)), 1000);
        let kept = (
            crop.crop_x_milli.min(1000 - w),
            crop.crop_y_milli.min(1000 - h),
            w,
            h,
        );
        if kept != self.milli(size) {
            self.frame = Some(kept);
        }
        self.straighten = crop.straighten.clamp(-MAX_STRAIGHTEN, MAX_STRAIGHTEN);
    }

    /// The crop in the turned frame, in thousandths of it: the member's own frame, else the
    /// centred rectangle of the chosen ratio.
    pub fn milli(self, size: Option<Size>) -> (u32, u32, u32, u32) {
        if let Some(frame) = self.frame {
            return frame;
        }
        let (Some(ratio), Some(size)) = (self.ratio.value(), size) else {
            return (0, 0, 1000, 1000);
        };
        let (w, h) = self.turned(size);
        let frame = f64::from(w) / f64::from(h);
        let milli = |fraction: f64| (fraction * 1000.0).round() as u32;
        if ratio >= frame {
            let side = frame / ratio;
            (0, milli((1.0 - side) / 2.0), 1000, milli(side))
        } else {
            let side = ratio / frame;
            (milli((1.0 - side) / 2.0), 0, milli(side), 1000)
        }
    }

    pub fn changes(self, size: Option<Size>) -> bool {
        !self.quarters.is_multiple_of(4)
            || self.flip
            || self.straighten != 0
            || self.milli(size) != (0, 0, 1000, 1000)
    }

    /// The size to save, as `RoomPhotoColours` rounds it; even for a video.
    pub fn saved(self, size: Size, video: bool) -> Size {
        let size = if video { size } else { held(size) };
        let (width, height) = self.turned(size);
        let (_, _, w, h) = self.milli(Some(size));
        let side = |milli: u32, whole: u32| {
            let pixels = (u64::from(milli) * u64::from(whole) + 500) / 1000;
            let pixels = u32::try_from(pixels).unwrap_or(whole).clamp(1, whole);
            if video { (pixels & !1).max(2) } else { pixels }
        };
        (side(w, width), side(h, height))
    }
}

fn held((width, height): Size) -> Size {
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= MAX_PHOTO_PIXELS {
        return (width, height);
    }
    let scale = (MAX_PHOTO_PIXELS as f64 / pixels as f64).sqrt();
    let side = |side: u32| ((f64::from(side) * scale).floor() as u32).max(1);
    (side(width), side(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cropped(x: u32, y: u32, w: u32, h: u32, straighten: i32) -> wire::RoomPhotoCropped {
        wire::RoomPhotoCropped {
            crop_x_milli: x,
            crop_y_milli: y,
            crop_w_milli: w,
            crop_h_milli: h,
            straighten,
        }
    }

    #[test]
    fn a_dragged_crop_stays_inside_the_frame_and_wins_over_the_ratio() {
        let size = Some((4000, 3000));
        let mut crop = Crop {
            ratio: Ratio::Square,
            ..Crop::default()
        };
        crop.accept(&cropped(900, 0, 400, 10, 40), size, false);
        assert_eq!(crop.frame, Some((600, 0, 400, 50)));
        assert_eq!(crop.straighten, 15);
        assert_eq!(crop.milli(size), (600, 0, 400, 50));
    }

    #[test]
    fn straightening_alone_keeps_the_ratio_the_member_chose() {
        let size = Some((4000, 3000));
        let mut crop = Crop {
            ratio: Ratio::Square,
            ..Crop::default()
        };
        crop.accept(&cropped(125, 0, 750, 1000, 3), size, false);
        assert_eq!((crop.frame, crop.straighten), (None, 3));
    }

    #[test]
    fn a_ratio_crops_the_middle_of_the_turned_frame() {
        let size = Some((4000, 3000));
        let square = Crop {
            ratio: Ratio::Square,
            ..Crop::default()
        };
        assert_eq!(square.milli(size), (125, 0, 750, 1000));
        let turned = Crop {
            quarters: 1,
            ..square
        };
        assert_eq!(turned.milli(size), (0, 125, 1000, 750));
        let wide = Crop {
            ratio: Ratio::ThreeTwo,
            ..Crop::default()
        };
        assert_eq!(wide.milli(size), (0, 56, 1000, 889));
        assert_eq!(Crop::default().milli(size), (0, 0, 1000, 1000));
        assert_eq!(square.milli(None), (0, 0, 1000, 1000));
        assert!(!square.changes(Some((500, 500))));
    }

    #[test]
    fn a_video_is_always_saved_in_even_numbers() {
        for size in [(1920, 1080), (1079, 1919), (641, 361), (65, 67)] {
            for quarters in 0..4 {
                for (w, h) in [(1000, 1000), (333, 777), (501, 499), (1, 1)] {
                    let mut crop = Crop {
                        quarters,
                        ..Crop::default()
                    };
                    crop.accept(&cropped(100, 100, w, h, 0), Some(size), true);
                    let (width, height) = crop.saved(size, true);
                    let whole = crop.turned(size);
                    assert_eq!((width % 2, height % 2), (0, 0), "{size:?} {crop:?}");
                    assert!(width >= MIN_VIDEO_SIDE && width <= whole.0, "{width}");
                    assert!(height >= MIN_VIDEO_SIDE && height <= whole.1, "{height}");
                }
            }
        }
        assert_eq!(
            Crop::default().saved((1920, 1080), true),
            (1920, 1080),
            "an uncropped video keeps its size"
        );
    }

    #[test]
    fn a_photo_keeps_its_pixels_up_to_what_a_phone_holds() {
        let turned = Crop {
            quarters: 1,
            ..Crop::default()
        };
        assert_eq!(turned.saved((4001, 3001), false), (3001, 4001));
        let (width, height) = Crop::default().saved((8064, 6048), false);
        assert!(u64::from(width) * u64::from(height) <= MAX_PHOTO_PIXELS);
        assert_eq!((width, height), (5656, 4242));
    }
}
