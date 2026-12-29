//! `contracts/photos/edit-render.json`: a small picture, some plans, and the pixels a phone must
//! make of them. `CENTRAID_UPDATE_FIXTURES=1 cargo test -p centraid-screens --lib edit::render`
//! writes it again. The renderer here is a plain reading of `RoomPhotoColours` and ships nowhere.

use centraid_api_proto::core_v1 as wire;
use serde_json::{Value, json};

use super::auto::{self, Fix};
use super::colour::{Filter, Slide};
use super::drawing::{DrawTool, Drawing, Ink};
use super::frame::{Crop, Ratio};
use super::{Original, Plan};

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/photos/edit-render.json"
);

type Rgb = [u8; 3];

#[derive(Clone)]
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<Rgb>,
}

impl Picture {
    fn drawn(width: u32, height: u32, at: impl Fn(u32, u32) -> Rgb) -> Self {
        Self {
            width,
            height,
            pixels: (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| at(x, y))
                .collect(),
        }
    }

    fn at(&self, x: u32, y: u32) -> Rgb {
        self.pixels[(y * self.width + x) as usize]
    }

    fn rows(&self) -> Vec<String> {
        self.pixels
            .chunks(self.width as usize)
            .map(|row| row.iter().map(hex).collect::<Vec<_>>().join(" "))
            .collect()
    }

    fn json(&self) -> Value {
        json!({ "width": self.width, "height": self.height, "rows": self.rows() })
    }
}

fn hex(pixel: &Rgb) -> String {
    let [r, g, b] = pixel;
    format!("{r:02x}{g:02x}{b:02x}")
}

/// Greys across the top, then ramps of each colour, skin, sky and leaves, no two pixels alike in
/// place so that a wrong turn shows.
fn picture() -> Picture {
    Picture::drawn(12, 8, |x, y| {
        let ramp = u8::try_from(x * 255 / 11).expect("a level");
        let low = u8::try_from(x * 9).expect("a level");
        match y {
            0 => [ramp; 3],
            1 => [ramp, 0, 0],
            2 => [0, ramp, 0],
            3 => [0, 0, ramp],
            4 => [255, 255 - ramp, low],
            5 => [224 - low, 172 - low, 140 - low],
            6 => [90 + low, 150 + low, 235],
            _ => [60, 90 + low, 40 + low],
        }
    })
}

fn turned(picture: &Picture, quarters: u32, flip: bool) -> Picture {
    let flipped = if flip {
        Picture::drawn(picture.width, picture.height, |x, y| {
            picture.at(picture.width - 1 - x, y)
        })
    } else {
        picture.clone()
    };
    (0..quarters).fold(flipped, |now, _| {
        Picture::drawn(now.height, now.width, |x, y| now.at(y, now.height - 1 - x))
    })
}

fn coloured([r, g, b]: Rgb, colours: &wire::RoomPhotoColours) -> Rgb {
    let [r, g, b] = [r, g, b].map(|level| i64::from(colours.curve[usize::from(level)]));
    [0, 1, 2].map(|row| {
        let m = &colours.matrix[row * 5..row * 5 + 5];
        let level = i64::from(m[0]) * r
            + i64::from(m[1]) * g
            + i64::from(m[2]) * b
            + i64::from(m[3]) * 255
            + i64::from(m[4]);
        u8::try_from(((level + 2048) >> 12).clamp(0, 255)).expect("a level")
    })
}

fn render(picture: &Picture, plan: &Plan) -> Picture {
    let crop = *plan.crop.now();
    let size = (picture.width, picture.height);
    let whole = turned(picture, crop.quarters, crop.flip);
    let (x, y, _, _) = crop.milli(Some(size));
    let edge = |milli: u32, side: u32| (milli * side + 500) / 1000;
    let (width, height) = crop.saved(size, false);
    let left = edge(x, whole.width).min(whole.width - width);
    let top = edge(y, whole.height).min(whole.height - height);
    let colours = plan.colours();
    Picture::drawn(width, height, |x, y| {
        coloured(whole.at(left + x, top + y), &colours)
    })
}

fn colours_json(colours: &wire::RoomPhotoColours) -> Value {
    json!({
        "matrix": colours.matrix.chunks(5).collect::<Vec<_>>(),
        "curve": colours.curve.chunks(32)
            .map(|steps| steps.iter().map(|step| format!("{step:02x}")).collect::<String>())
            .collect::<Vec<_>>(),
        "unchanged": colours.unchanged,
    })
}

fn plans() -> Vec<(&'static str, Plan)> {
    let plan = |change: &dyn Fn(&mut Plan)| {
        let mut plan = Plan::default();
        change(&mut plan);
        plan
    };
    let slid = |slides: &'static [(Slide, i64)]| {
        plan(&|plan| {
            plan.adjust.change(|adjust| {
                for (slide, value) in slides {
                    adjust.sliders.set(*slide, *value);
                }
            });
        })
    };
    let filtered = |filter: Filter, strength: i32| {
        plan(&|plan| {
            plan.look.change(|look| {
                look.filter = filter;
                look.strength = strength;
            });
        })
    };
    vec![
        ("nothing changed", Plan::default()),
        (
            "turned once",
            plan(&|plan| plan.crop.change(|crop| crop.quarters = 1)),
        ),
        (
            "flipped, then turned three times",
            plan(&|plan| {
                plan.crop.change(|crop| {
                    crop.quarters = 3;
                    crop.flip = true;
                });
            }),
        ),
        (
            "the middle square of a turned photo",
            plan(&|plan| {
                plan.crop.change(|crop| {
                    crop.quarters = 1;
                    crop.ratio = Ratio::Square;
                });
            }),
        ),
        (
            "a dragged crop that rounds",
            plan(&|plan| {
                plan.crop
                    .change(|crop| crop.frame = Some((210, 185, 540, 440)));
            }),
        ),
        ("brighter", slid(&[(Slide::Brightness, 60)])),
        ("darker", slid(&[(Slide::Brightness, -100)])),
        ("more contrast", slid(&[(Slide::Contrast, 100)])),
        ("less contrast", slid(&[(Slide::Contrast, -100)])),
        ("more colour", slid(&[(Slide::Colour, 100)])),
        ("no colour", slid(&[(Slide::Colour, -100)])),
        ("warmer", slid(&[(Slide::Warmth, 100)])),
        ("cooler", slid(&[(Slide::Warmth, -100)])),
        ("lighter shadows", slid(&[(Slide::Shadows, 100)])),
        ("deeper shadows", slid(&[(Slide::Shadows, -100)])),
        ("vivid", filtered(Filter::Vivid, 100)),
        ("warm at 70", filtered(Filter::Warm, 70)),
        ("cool", filtered(Filter::Cool, 100)),
        ("soft at 10", filtered(Filter::Soft, 10)),
        ("mono", filtered(Filter::Mono, 100)),
        (
            "cropped, adjusted and filtered together",
            plan(&|plan| {
                plan.crop.change(|crop| {
                    crop.quarters = 2;
                    crop.flip = true;
                    crop.frame = Some((100, 100, 800, 700));
                });
                plan.adjust.change(|adjust| {
                    for (slide, value) in [
                        (Slide::Brightness, 18),
                        (Slide::Contrast, 25),
                        (Slide::Colour, -30),
                        (Slide::Warmth, 40),
                        (Slide::Shadows, 35),
                    ] {
                        adjust.sliders.set(slide, value);
                    }
                });
                plan.look.change(|look| {
                    look.filter = Filter::Soft;
                    look.strength = 55;
                });
            }),
        ),
    ]
}

/// Where places on the upright original land, which a phone's own geometry must agree with.
fn places() -> Vec<Value> {
    let size = (400, 300);
    let crops = [
        Crop {
            straighten: 10,
            ..Crop::default()
        },
        Crop {
            quarters: 1,
            straighten: -15,
            ..Crop::default()
        },
        Crop {
            quarters: 2,
            flip: true,
            straighten: 4,
            frame: Some((100, 200, 600, 500)),
            ..Crop::default()
        },
    ];
    crops
        .into_iter()
        .map(|crop| {
            let placing = crop.placing(Some(size));
            let (x, y, w, h) = crop.milli(Some(size));
            let places = [(0.5, 0.5), (0.3, 0.3), (0.7, 0.4), (0.4, 0.8)].map(|from| {
                let to = placing.finished(from);
                [from.0, from.1, to.0, to.1].map(|share| (share * 10_000.0_f64).round() as i64)
            });
            json!({
                "width": size.0,
                "height": size.1,
                "flip_horizontal": crop.flip,
                "quarters": crop.quarters,
                "straighten": crop.straighten,
                "crop": [x, y, w, h],
                "places": places,
            })
        })
        .collect()
}

fn sizes() -> Vec<Value> {
    let whole = Crop::default();
    let with = |ratio: Ratio, quarters: u32| Crop {
        ratio,
        quarters,
        ..whole
    };
    let dragged = Crop {
        frame: Some((101, 57, 333, 457)),
        ..whole
    };
    [
        (false, (4000, 3000), whole),
        (false, (8064, 6048), whole),
        (false, (8064, 6048), with(Ratio::ThreeTwo, 1)),
        (false, (4001, 2999), dragged),
        (true, (1920, 1080), whole),
        (true, (1921, 1079), whole),
        (true, (1920, 1080), with(Ratio::Tall, 0)),
        (true, (1080, 1920), with(Ratio::Wide, 0)),
        (true, (3840, 2160), with(Ratio::Square, 1)),
        (true, (1921, 1079), dragged),
        (true, (8192, 4320), whole),
    ]
    .into_iter()
    .map(|(video, (width, height), crop)| {
        let (x, y, w, h) = crop.milli(Some((width, height)));
        let (saved_width, saved_height) = crop.saved((width, height), video);
        json!({
            "video": video,
            "width": width,
            "height": height,
            "quarters": crop.quarters,
            "crop": [x, y, w, h],
            "saved": [saved_width, saved_height],
        })
    })
    .collect()
}

fn from_line((x, y): (f64, f64), points: &[(f64, f64)]) -> f64 {
    let ends = points
        .iter()
        .zip(points.iter().skip(1).chain(points.last()));
    ends.map(|(a, b)| {
        let (across, down) = (b.0 - a.0, b.1 - a.1);
        let length = across * across + down * down;
        let along = if length == 0.0 {
            0.0
        } else {
            (((x - a.0) * across + (y - a.1) * down) / length).clamp(0.0, 1.0)
        };
        (x - a.0 - along * across).hypot(y - a.1 - along * down)
    })
    .fold(f64::INFINITY, f64::min)
}

/// Lines over one flat colour, and the pixels that are surely inside or outside each of them.
fn drawn() -> Value {
    let (width, height) = (1000_u32, 600_u32);
    let flat = [90, 120, 150];
    let mut plan = Plan::default();
    plan.adjust
        .change(|adjust| adjust.sliders.set(Slide::Brightness, 50));
    let placing = Crop::default().placing(Some((width, height)));
    let mut drawing = Drawing::default();
    for (tool, ink, points) in [
        (DrawTool::Pen, Ink::Red, vec![1000, 2000, 9000, 2000]),
        (
            DrawTool::Marker,
            Ink::Yellow,
            vec![2000, 1000, 2000, 9000, 5000, 9000, 5000, 5000, 500, 5000],
        ),
        (DrawTool::Marker, Ink::Blue, vec![8000, 8000]),
        (DrawTool::Pen, Ink::White, vec![9000, 6000, 12_000, 6000]),
    ] {
        drawing
            .line(tool, ink, &points, &placing)
            .expect("room")
            .expect("a line");
    }
    let sent = drawing.sent(&placing, None, true);
    let (across, down) = (f64::from(width), f64::from(height));
    let mut samples = Vec::new();
    for y in (0..height).step_by(20) {
        for x in (0..width).step_by(20) {
            let mut pixel = coloured(flat, &plan.colours()).map(f64::from);
            let mut sure = true;
            let mut inside = false;
            for mark in &sent.marks {
                let Some(wire::room_photo_mark::Kind::Stroke(stroke)) = &mark.kind else {
                    continue;
                };
                let points: Vec<_> = stroke
                    .points
                    .chunks(2)
                    .map(|at| {
                        (
                            f64::from(at[0]) / 10_000.0 * across,
                            f64::from(at[1]) / 10_000.0 * down,
                        )
                    })
                    .collect();
                let away = from_line((f64::from(x) + 0.5, f64::from(y) + 0.5), &points);
                let half = f64::from(stroke.width) / 10_000.0 * across.max(down) / 2.0;
                sure &= (away - half).abs() >= 0.75;
                if away < half {
                    inside = true;
                    let share = f64::from(mark.opacity_percent) / 100.0;
                    for (channel, shift) in pixel.iter_mut().zip([16, 8, 0]) {
                        let ink = f64::from((mark.rgb >> shift) & 0xff);
                        *channel += (ink - *channel) * share;
                    }
                }
            }
            if sure && (inside || (x + y) % 200 == 0) {
                let rgb = pixel.map(|level| level.round() as u8);
                samples.push(json!([x, y, hex(&rgb)]));
            }
        }
    }
    json!({
        "width": width,
        "height": height,
        "original": hex(&flat),
        "colours": colours_json(&plan.colours()),
        "marks": sent.marks.iter().map(|mark| {
            let Some(wire::room_photo_mark::Kind::Stroke(stroke)) = &mark.kind else {
                unreachable!("only lines are drawn here")
            };
            json!({
                "rgb": format!("{:06x}", mark.rgb),
                "opacity_percent": mark.opacity_percent,
                "width": stroke.width,
                "points": stroke.points,
            })
        }).collect::<Vec<_>>(),
        "most_difference": 1,
        "samples": samples,
    })
}

fn case(name: &str, plan: &Plan, picture: &Picture) -> Value {
    let crop = *plan.crop.now();
    let original = Original {
        size: Some((picture.width, picture.height)),
        ..Original::default()
    };
    let (x, y, w, h) = crop.milli(original.size);
    json!({
        "name": name,
        "plan": {
            "flip_horizontal": crop.flip,
            "quarters": crop.quarters,
            "straighten": crop.straighten,
            "crop_x_milli": x,
            "crop_y_milli": y,
            "crop_w_milli": w,
            "crop_h_milli": h,
            "colours": colours_json(&plan.colours()),
        },
        "expected": render(picture, plan).json(),
    })
}

fn brightness_counts(picture: &Picture) -> Vec<u32> {
    let mut counts = vec![0; 256];
    for [r, g, b] in &picture.pixels {
        let level =
            (2126 * usize::from(*r) + 7152 * usize::from(*g) + 722 * usize::from(*b) + 5000)
                / 10_000;
        counts[level] += 1;
    }
    counts
}

fn contract() -> Value {
    let picture = picture();
    let counts = brightness_counts(&picture);
    json!({
        "about": "Made by crates/screens/src/room/photos/edit/render.rs. Pixels are RRGGBB, 8-bit sRGB as encoded, top row first. RoomPhotoColours in room.proto states the steps. `geometry` lists places on the upright original and where they land in the finished frame, across and down in ten-thousandths; a phone may be one pixel away. `sizes` gives the pixels to save, for a phone that measures an original nobody had. `drawing` gives lines over one flat colour and the pixels surely inside or outside them. A still photo must match exactly; a video frame, or a preview drawn on the graphics chip, may differ by `most_difference_on_the_graphics_chip` in each of red, green and blue.",
        "most_difference_on_the_graphics_chip": 1,
        "picture": picture.json(),
        "brightness_counts": counts
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0)
            .map(|(level, count)| json!([level, count]))
            .collect::<Vec<_>>(),
        "geometry": places(),
        "sizes": sizes(),
        "drawing": drawn(),
        "cases": plans()
            .iter()
            .map(|(name, plan)| case(name, plan, &picture))
            .collect::<Vec<_>>(),
    })
}

/// Indented like the other contracts, with each list of numbers on one line.
fn written(value: &Value, depth: usize) -> String {
    let pad = "  ".repeat(depth + 1);
    let end = "  ".repeat(depth);
    match value {
        Value::Array(items)
            if items
                .iter()
                .all(|item| item.is_number() || (items.len() == 3 && items[0].is_number())) =>
        {
            value.to_string()
        }
        Value::Array(items) => {
            let lines: Vec<_> = items
                .iter()
                .map(|item| format!("{pad}{}", written(item, depth + 1)))
                .collect();
            format!("[\n{}\n{end}]", lines.join(",\n"))
        }
        Value::Object(fields) => {
            let lines: Vec<_> = fields
                .iter()
                .map(|(key, item)| format!("{pad}{}: {}", json!(key), written(item, depth + 1)))
                .collect();
            format!("{{\n{}\n{end}}}", lines.join(",\n"))
        }
        plain => plain.to_string(),
    }
}

#[test]
fn the_phones_are_held_to_what_the_plan_says() {
    let made = contract();
    if std::env::var_os("CENTRAID_UPDATE_FIXTURES").is_some() {
        std::fs::write(PATH, format!("{}\n", written(&made, 0))).expect("the contract is written");
    }
    let kept = std::fs::read_to_string(PATH).expect("the contract is there");
    let kept: Value = serde_json::from_str(&kept).expect("the contract is JSON");
    assert_eq!(
        kept, made,
        "the edit draws something else: regenerate with CENTRAID_UPDATE_FIXTURES=1 only when it is meant"
    );
}

#[test]
fn a_saved_photo_is_within_the_most_pixels_and_a_saved_video_is_even() {
    for size in sizes() {
        let side = |at: usize| size["saved"][at].as_u64().expect("a side");
        if size["video"] == true {
            assert_eq!((side(0) % 2, side(1) % 2), (0, 0), "{size}");
        } else {
            assert!(side(0) * side(1) <= 24_000_000, "{size}");
        }
    }
}

#[test]
fn every_case_but_the_first_changes_the_picture() {
    let picture = picture();
    for (name, plan) in plans() {
        let same = render(&picture, &plan).rows() == picture.rows();
        assert_eq!(same, name == "nothing changed", "{name}");
    }
}

#[test]
fn the_sampled_pixels_show_every_line_and_the_photo_beside_them() {
    let samples = drawn()["samples"].clone();
    let colours: std::collections::BTreeSet<_> = samples
        .as_array()
        .expect("samples")
        .iter()
        .map(|sample| sample[2].to_string())
        .collect();
    assert_eq!(colours.len(), 6, "{colours:?}");
}

#[test]
fn a_fix_of_a_dark_photo_spreads_its_tones() {
    let night = Picture::drawn(16, 16, |x, y| {
        let level = u8::try_from((x * y) / 3 + 10).expect("a level");
        [level, level, level.saturating_add(9)]
    });
    let Fix::Set(sliders) = auto::fix(&brightness_counts(&night)) else {
        panic!("a dark photo is worth fixing");
    };
    let mut plan = Plan::default();
    plan.adjust.change(|adjust| adjust.sliders = sliders);
    let middle = |picture: &Picture| {
        let mut greens: Vec<_> = picture.pixels.iter().map(|pixel| pixel[1]).collect();
        greens.sort_unstable();
        greens[greens.len() / 2]
    };
    assert!(middle(&render(&night, &plan)) > middle(&night) + 10);
}
