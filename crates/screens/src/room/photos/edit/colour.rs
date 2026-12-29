//! What Adjust and Filters do to a colour. Brightness, shadows and contrast become the tone curve;
//! colour, warmth and then the filter become the matrix. Both are worked out by adding, multiplying
//! and dividing alone, so every machine gets the same numbers. `RoomPhotoColours` states how a phone
//! applies them.

use centraid_api_proto::core_v1 as wire;

const ONE: f64 = 4096.0;
const LEVELS: f64 = 255.0;
const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::room::photos) enum Slide {
    Brightness,
    Contrast,
    Colour,
    Warmth,
    Shadows,
}

impl Slide {
    pub const ALL: [Self; 5] = [
        Self::Brightness,
        Self::Contrast,
        Self::Colour,
        Self::Warmth,
        Self::Shadows,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Colour => "colour",
            Self::Warmth => "warmth",
            Self::Shadows => "shadows",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|slide| slide.id() == id)
    }
}

/// The five sliders, each −100 to 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) struct Sliders([i32; 5]);

impl Sliders {
    pub const MOST: i32 = 100;

    pub fn get(self, slide: Slide) -> i32 {
        self.0[slide as usize]
    }

    pub fn set(&mut self, slide: Slide, value: i64) {
        self.0[slide as usize] = value.clamp(-100, 100) as i32;
    }

    fn part(self, slide: Slide) -> f64 {
        f64::from(self.get(slide)) / 100.0
    }

    /// Where a tone from 0 to 1 goes.
    pub fn tone(self, tone: f64) -> f64 {
        let brightness = self.part(Slide::Brightness);
        let shadows = self.part(Slide::Shadows);
        let contrast = self.part(Slide::Contrast);
        let lit = tone + brightness * tone * (1.0 - tone);
        let dark = 1.0 - lit;
        let reach = if shadows > 0.0 { 2.0 } else { 1.0 };
        let lifted = lit + shadows * reach * lit * dark * dark * dark;
        let slope = if contrast > 0.0 {
            1.0 + contrast
        } else {
            1.0 + contrast / 2.0
        };
        (0.5 + (lifted - 0.5) * slope).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) enum Filter {
    #[default]
    Original,
    Vivid,
    Warm,
    Cool,
    Soft,
    Mono,
}

impl Filter {
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::Vivid,
        Self::Warm,
        Self::Cool,
        Self::Soft,
        Self::Mono,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Vivid => "vivid",
            Self::Warm => "warm",
            Self::Cool => "cool",
            Self::Soft => "soft",
            Self::Mono => "mono",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.id() == id)
    }

    fn matrix(self) -> Matrix {
        const SEPIA: Matrix = Matrix([
            [0.393, 0.769, 0.189, 0.0],
            [0.349, 0.686, 0.168, 0.0],
            [0.272, 0.534, 0.131, 0.0],
        ]);
        match self {
            Self::Original => Matrix::SAME,
            Self::Vivid => Matrix::colour(1.6).then(&Matrix::contrast(1.08)),
            Self::Warm => Matrix::SAME.toward(&SEPIA, 0.35).then(&Matrix::colour(1.3)),
            Self::Cool => Matrix::colour(0.9).then(&Matrix::gains([0.92, 1.0, 1.12])),
            Self::Soft => Matrix::contrast(0.82).then(&Matrix::gains([1.1; 3])),
            Self::Mono => Matrix::colour(0.0),
        }
    }
}

/// Red, green and blue out of red, green, blue and one, a level being 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Matrix([[f64; 4]; 3]);

impl Matrix {
    const SAME: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    fn colour(amount: f64) -> Self {
        let mut out = Self::SAME;
        for (row, cells) in out.0.iter_mut().enumerate() {
            for (cell, luma) in cells.iter_mut().zip(LUMA) {
                *cell = luma * (1.0 - amount);
            }
            cells[row] += amount;
        }
        out
    }

    fn gains(gains: [f64; 3]) -> Self {
        let mut out = Self::SAME;
        for (row, gain) in gains.into_iter().enumerate() {
            out.0[row][row] = gain;
        }
        out
    }

    fn contrast(slope: f64) -> Self {
        let mut out = Self::gains([slope; 3]);
        for row in &mut out.0 {
            row[3] = (1.0 - slope) / 2.0;
        }
        out
    }

    fn then(&self, next: &Self) -> Self {
        let mut out = Self([[0.0; 4]; 3]);
        for (row, cells) in out.0.iter_mut().enumerate() {
            for (column, cell) in cells.iter_mut().enumerate() {
                *cell = (0..3).map(|k| next.0[row][k] * self.0[k][column]).sum();
            }
            cells[3] += next.0[row][3];
        }
        out
    }

    fn toward(&self, other: &Self, share: f64) -> Self {
        let mut out = *self;
        for (row, cells) in out.0.iter_mut().enumerate() {
            for (column, cell) in cells.iter_mut().enumerate() {
                *cell += (other.0[row][column] - *cell) * share;
            }
        }
        out
    }

    fn sent(&self) -> Vec<i32> {
        let mut out = Vec::with_capacity(20);
        for [red, green, blue, constant] in self.0 {
            out.extend([red, green, blue].map(|cell| (cell * ONE).round() as i32));
            out.extend([0, (constant * LEVELS * ONE).round() as i32]);
        }
        out.extend([0, 0, 0, ONE as i32, 0]);
        out
    }
}

/// The one matrix and the one curve of `sliders`, then `filter` at `strength` (0 to 100).
pub(in crate::room::photos) fn colours(
    sliders: Sliders,
    filter: Filter,
    strength: i32,
) -> wire::RoomPhotoColours {
    let curve: Vec<u8> = (0..=255_u8)
        .map(|level| (sliders.tone(f64::from(level) / LEVELS) * LEVELS).round() as u8)
        .collect();
    let warmth = sliders.part(Slide::Warmth) * 0.2;
    let matrix = Matrix::colour(1.0 + sliders.part(Slide::Colour))
        .then(&Matrix::gains([1.0 + warmth, 1.0, 1.0 - warmth]))
        .then(&Matrix::SAME.toward(&filter.matrix(), f64::from(strength.clamp(0, 100)) / 100.0))
        .sent();
    let unchanged =
        matrix == Matrix::SAME.sent() && curve.iter().zip(0..=255_u8).all(|(to, from)| *to == from);
    wire::RoomPhotoColours {
        matrix,
        curve,
        unchanged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sliders(values: [i64; 5]) -> Sliders {
        let mut out = Sliders::default();
        for (slide, value) in Slide::ALL.into_iter().zip(values) {
            out.set(slide, value);
        }
        out
    }

    #[test]
    fn nothing_set_changes_nothing_and_says_so() {
        for (filter, strength) in [(Filter::Original, 100), (Filter::Vivid, 0)] {
            let same = colours(Sliders::default(), filter, strength);
            assert!(same.unchanged);
            assert_eq!(same.curve, (0..=255).collect::<Vec<u8>>());
            assert_eq!(same.matrix.len(), 20);
            for (at, cell) in same.matrix.iter().enumerate() {
                assert_eq!(*cell, if at % 6 == 0 { 4096 } else { 0 }, "cell {at}");
            }
        }
        for slide in Slide::ALL {
            for value in [-2, 2, -40, 40] {
                let mut one = Sliders::default();
                one.set(slide, value);
                assert!(
                    !colours(one, Filter::Original, 100).unchanged,
                    "{slide:?} {value}"
                );
            }
        }
    }

    #[test]
    fn every_curve_rises_and_every_coefficient_fits_the_phones() {
        let ends = [-100, 0, 100];
        for brightness in ends {
            for contrast in ends {
                for colour in ends {
                    for warmth in ends {
                        for shadows in ends {
                            let set = sliders([brightness, contrast, colour, warmth, shadows]);
                            for filter in Filter::ALL {
                                let out = colours(set, filter, 100);
                                assert_eq!(out.curve.len(), 256);
                                assert!(out.curve.is_sorted(), "{set:?}");
                                for (at, cell) in out.matrix.iter().enumerate() {
                                    assert!(
                                        at % 5 == 4 || i16::try_from(*cell).is_ok(),
                                        "{set:?} {filter:?} cell {at} is {cell}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_slider_stops_at_a_hundred_either_way() {
        let mut set = Sliders::default();
        set.set(Slide::Warmth, 400);
        assert_eq!(set.get(Slide::Warmth), Sliders::MOST);
        set.set(Slide::Warmth, i64::MIN);
        assert_eq!(set.get(Slide::Warmth), -Sliders::MOST);
    }

    #[test]
    fn colour_at_its_least_and_mono_are_grey_and_greys_keep_their_tone() {
        for out in [
            colours(sliders([0, 0, -100, 0, 0]), Filter::Original, 100),
            colours(Sliders::default(), Filter::Mono, 100),
        ] {
            assert_eq!(out.matrix[0..5], out.matrix[5..10]);
            assert_eq!(out.matrix[5..10], out.matrix[10..15]);
            let sum: i32 = out.matrix[0..3].iter().sum();
            assert!((sum - 4096).abs() <= 1, "{sum}");
        }
    }
}
