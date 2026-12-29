//! Auto-fix: the ordinary sliders, chosen from how many pixels have each brightness. Warmth is left
//! alone, for brightness says nothing of it.

use super::colour::{Slide, Sliders};

const STEPS: usize = 256;
/// The middle tone of a photo that needs no more light, and the tone a fix aims for.
const LIT: std::ops::RangeInclusive<f64> = 0.35..=0.65;
const AIM: f64 = 0.45;
/// The share of the range an ordinary photo covers, without its darkest and brightest hundredth.
const SPREAD: f64 = 0.75;
const FULL: f64 = 0.92;
const MOST_LIGHT: f64 = 0.6;
const MOST_CONTRAST: f64 = 0.6;
const MOST_SHADOWS: f64 = 0.4;
/// A photo whose tones lie closer than this is one flat colour: there is nothing to stretch.
const FLAT: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::room::photos) enum Fix {
    /// The phone could not read the photo.
    Unread,
    /// Nothing would be better.
    Good,
    Set(Sliders),
}

pub(in crate::room::photos) fn fix(counts: &[u32]) -> Fix {
    let total: u64 = counts.iter().map(|count| u64::from(*count)).sum();
    if counts.len() != STEPS || total == 0 {
        return Fix::Unread;
    }
    let tone_at = |share_of_hundred: u64| {
        let wanted = (total * share_of_hundred).div_ceil(100).max(1);
        let mut seen = 0;
        let step = counts
            .iter()
            .position(|count| {
                seen += u64::from(*count);
                seen >= wanted
            })
            .unwrap_or(STEPS - 1);
        step as f64 / (STEPS - 1) as f64
    };
    let (darkest, middle, brightest) = (tone_at(1), tone_at(50), tone_at(99));
    if brightest - darkest < FLAT {
        return Fix::Good;
    }

    let mut sliders = Sliders::default();
    let set = |sliders: &mut Sliders, slide, part: f64| {
        sliders.set(slide, (part * 100.0).round() as i64);
    };
    if !LIT.contains(&middle) {
        let light = (AIM - middle) / (middle * (1.0 - middle)).max(0.01);
        set(
            &mut sliders,
            Slide::Brightness,
            light.clamp(-MOST_LIGHT, MOST_LIGHT),
        );
    }

    let deep = counts
        .iter()
        .enumerate()
        .filter(|(step, _)| sliders.tone(*step as f64 / (STEPS - 1) as f64) < 0.2)
        .map(|(_, count)| u64::from(*count))
        .sum::<u64>() as f64
        / total as f64;
    if deep > 0.3 {
        set(&mut sliders, Slide::Shadows, (deep - 0.3).min(MOST_SHADOWS));
    }

    let (low, high) = (sliders.tone(darkest), sliders.tone(brightest));
    // Contrast turns about the middle, so on a photo still dark or bright it would undo the light.
    if high - low < SPREAD && LIT.contains(&sliders.tone(middle)) {
        let room = [0.5 - low, high - 0.5]
            .into_iter()
            .filter(|reach| *reach > 0.0)
            .map(|reach| 0.5 / reach)
            .fold(f64::INFINITY, f64::min);
        let slope = (FULL / (high - low)).min(room);
        let contrast = (slope - 1.0).clamp(0.0, MOST_CONTRAST);
        set(&mut sliders, Slide::Contrast, contrast);
        set(&mut sliders, Slide::Colour, contrast / 3.0);
    }

    if sliders == Sliders::default() {
        Fix::Good
    } else {
        Fix::Set(sliders)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spread(from: usize, to: usize) -> Vec<u32> {
        (0..STEPS)
            .map(|step| if (from..=to).contains(&step) { 10 } else { 0 })
            .collect()
    }

    fn set(counts: &[u32]) -> Sliders {
        match fix(counts) {
            Fix::Set(sliders) => sliders,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_dark_photo_is_lit_and_its_shadows_opened() {
        let sliders = set(&spread(0, 80));
        assert!(sliders.get(Slide::Brightness) >= 40, "{sliders:?}");
        assert!(sliders.get(Slide::Shadows) > 0, "{sliders:?}");
        assert_eq!(sliders.get(Slide::Warmth), 0);
        assert!(sliders.tone(40.0 / 255.0) > 40.0 / 255.0);
    }

    #[test]
    fn a_washed_out_photo_is_stretched_and_loses_no_tone() {
        let sliders = set(&spread(90, 170));
        assert!(sliders.get(Slide::Contrast) >= 40, "{sliders:?}");
        assert!(sliders.get(Slide::Colour) > 0, "{sliders:?}");
        assert_eq!(sliders.get(Slide::Brightness), 0);
        assert!(sliders.tone(90.0 / 255.0) > 0.0);
        assert!(sliders.tone(170.0 / 255.0) < 1.0);
    }

    #[test]
    fn a_photo_too_bright_is_brought_down() {
        assert!(set(&spread(170, 255)).get(Slide::Brightness) < 0);
    }

    #[test]
    fn a_good_photo_and_a_single_colour_are_left_as_they_are() {
        assert_eq!(fix(&spread(5, 250)), Fix::Good);
        for step in [0, 12, 128, 255] {
            assert_eq!(fix(&spread(step, step)), Fix::Good, "{step}");
        }
    }

    #[test]
    fn an_empty_or_short_histogram_is_unread() {
        assert_eq!(fix(&[0; STEPS]), Fix::Unread);
        assert_eq!(fix(&[]), Fix::Unread);
        assert_eq!(fix(&[4; 16]), Fix::Unread);
    }

    #[test]
    fn a_huge_photo_does_not_overflow() {
        assert_eq!(fix(&[u32::MAX; STEPS]), Fix::Good);
    }
}
