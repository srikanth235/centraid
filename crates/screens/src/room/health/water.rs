use centraid_domain::apps::health::water as drinks;

use super::*;
use crate::kit::quantity::{Quantity, UnitsPref};

pub(super) const WATER: &str = "health/water";
const SIZES: &str = "health/water/sizes";
const OTHER: &str = "health/water/other";
const SIZES_KEY: &str = "settings.water";
const METRIC: &str = "water_ml";
const PAGE: usize = 50;
const ML_PER_FL_OZ: f64 = 29.573_529_562_5;
const LARGEST_ML: f64 = 1_000_000.0;

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(WATER, || Box::new(WaterRoom::default()))
        .exact(SIZES, || Box::new(SizesSheet::default()))
        .exact(OTHER, || Box::new(OtherSheet::default()))
}

#[derive(Clone, Copy)]
struct Sizes {
    glass: i64,
    bottle: i64,
}

fn sizes(b: &mut Build<'_>) -> Result<Sizes, super::super::door::Refused> {
    let kept = b
        .door
        .device_get(SIZES_KEY)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|kept| {
            Some(Sizes {
                glass: kept.get("glass_ml")?.as_i64().filter(|ml| *ml > 0)?,
                bottle: kept.get("bottle_ml")?.as_i64().filter(|ml| *ml > 0)?,
            })
        });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let last = b.run(&drinks::SIZES, &Args::new())?.rows.into_iter().next();
    Ok(last.map_or(
        Sizes {
            glass: 250,
            bottle: 500,
        },
        |last| Sizes {
            glass: last.glass_ml,
            bottle: last.bottle_ml,
        },
    ))
}

fn pref(door: &dyn Door) -> UnitsPref {
    quantity_pref(member_units(door))
}

fn said(door: &dyn Door, ml: i64) -> String {
    Quantity::millilitres(ml as f64).words(EN, pref(door))
}

fn typed_unit(door: &dyn Door) -> String {
    match member_units(door) {
        Units::Metric => quantity_words::unit_ml(EN),
        Units::Imperial => quantity_words::unit_fl_oz(EN),
    }
}

fn typed_amount(door: &dyn Door, ml: i64) -> String {
    match member_units(door) {
        Units::Metric => ml.to_string(),
        Units::Imperial => fmt_num(ml as f64 / ML_PER_FL_OZ),
    }
}

fn amount(fields: &mut super::super::field::Fields, door: &dyn Door, name: &str) -> Option<i64> {
    let typed = fields.value(name).unwrap_or_default().trim();
    let ml = crate::kit::typed::number(typed).map(|value| match member_units(door) {
        Units::Metric => value,
        Units::Imperial => value * ML_PER_FL_OZ,
    });
    let sentence = match ml {
        None => shared::value_not_a_number(EN),
        Some(ml) if ml > LARGEST_ML => words::water_too_much(EN),
        Some(ml) if ml < 0.5 => shared::value_above_zero(EN),
        Some(ml) => return Some(crate::kit::quantity::round(ml)),
    };
    fields.refuse(name, &sentence);
    None
}

fn log(door: &dyn Door, size: &str, ml: i64) -> Result<Outcome, super::super::door::Refused> {
    let now = door.now_ms();
    let at = centraid_vault::clock::format_iso_ms(now);
    let done = door.act(&Act::new(
        "reading.log",
        json!({
            "id": super::super::mint_uuid_v7(now),
            "at": at,
            "offset_min": door.offset_min(&at).unwrap_or_default(),
            "size": size,
            "ml": ml,
        }),
    ))?;
    Ok(Outcome::done(
        &fill(&words::water_added(EN), &[("amount", &said(door, ml))]),
        done.undo,
    ))
}

#[derive(Default)]
struct WaterRoom {
    loaded: usize,
    point: String,
}

/// What stands on Summary: today's drinks, or the way back to a week that has some.
pub(super) fn summary(b: &mut Build<'_>) -> Option<(String, String)> {
    let today = b.door.today();
    let week = b
        .run(&drinks::WEEK, &Args::new().day("day", &today))
        .ok()?
        .rows;
    let last = week.last()?;
    let meta = if last.day == today {
        fill(&words::so_far(EN), &[("amount", &said(b.door, last.ml))])
    } else {
        String::new()
    };
    Some((words::water_title(EN), meta))
}

fn week_chart(
    b: &mut Build<'_>,
    week: &[drinks::Day],
    today: &str,
    point: &str,
) -> wire::RoomBlock {
    let first = shift_day(today, -6);
    let most = week.iter().map(|day| day.ml).max().unwrap_or_default();
    let points = week
        .iter()
        .map(|day| {
            let running = day.day == today;
            let amount = said(b.door, day.ml);
            let when = if running {
                words::when_so_far(EN)
            } else {
                crate::kit::civil::weekday_full(EN, &day.day)
            };
            wire::RoomChartPoint {
                id: day.day.clone(),
                x: crate::kit::civil::epoch_day_of(&day.day)
                    .zip(crate::kit::civil::epoch_day_of(&first))
                    .map_or(0.0, |(day, first)| (day - first) as f64),
                y: day.ml as f64,
                x_label: crate::kit::civil::weekday_short(EN, &day.day),
                a11y_label: format!("{when} · {amount}"),
                y_label: amount,
                running,
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();
    let selector_id = blocks::canvas(&mut b.sel, "chart/water", "chart:water");
    blocks::chart(wire::RoomChart {
        selector_id,
        summary: words::water_week(EN),
        readout_point_id: if points.iter().any(|day| day.id == point) {
            point.to_owned()
        } else {
            String::new()
        },
        series: vec![wire::RoomChartSeries {
            id: METRIC.to_owned(),
            label: words::water_title(EN),
            hue_key: "app.health".to_owned(),
            mark: wire::RoomChartMark::Bar as i32,
            stack: String::new(),
            points,
        }],
        x_ticks: (0..7)
            .map(|at| wire::RoomChartTick {
                at: at as f64,
                label: crate::kit::civil::weekday_short(EN, &shift_day(&first, at))
                    .chars()
                    .take(1)
                    .collect(),
            })
            .collect(),
        y_ticks: vec![wire::RoomChartTick {
            at: most as f64,
            label: said(b.door, most),
        }],
        rules: Vec::new(),
        empty_sentence: words::period_empty(EN),
        bare: true,
        compact: false,
    })
}

impl RoomScreen for WaterRoom {
    fn key(&self) -> String {
        WATER.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let frame = room(wire::RoomKind::PushedPage, WATER)
            .title(&words::water_title(EN))
            .subtitle(&crate::kit::civil::long(EN, &today, &today))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/sizes",
                wire::RoomKeyRole::Tool,
                "Sliders",
                &words::water_sizes(EN),
                Handler::Open(SIZES.to_owned()),
            );
        let by_day = Args::new().day("day", &today);
        let read = b
            .run(&drinks::WEEK, &by_day)
            .and_then(|week| Ok((week, b.reload(&drinks::DAY, &by_day, self.loaded)?)))
            .and_then(|(week, day)| Ok((week.rows, day, sizes(b)?)));
        let (week, day, sizes) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if let Some(total) = week.last().filter(|day| day.day == today) {
            let (figure, unit) = Quantity::millilitres(total.ml as f64).figure(EN, pref(b.door));
            let unit = fill(&words::so_far(EN), &[("amount", &unit)]);
            content.push(blocks::figure_block(wire::RoomFigure {
                value: format!("{figure} {unit}"),
                value_parts: vec![
                    blocks::figure_part(&figure, false),
                    blocks::figure_part(&unit, true),
                ],
                bare: true,
                ..Default::default()
            }));
        } else {
            content.push(blocks::quiet(&words::nothing_today(EN)));
        }
        let keys = [
            ("glass", words::water_glass(EN), Some(sizes.glass), "Glass"),
            (
                "bottle",
                words::water_bottle(EN),
                Some(sizes.bottle),
                "Water",
            ),
            ("other", words::water_other(EN), None, "Plus"),
        ]
        .into_iter()
        .map(|(id, label, ml, icon)| {
            let (label, handler) = match ml {
                Some(ml) => (
                    format!("{label}\n{}", said(b.door, ml)),
                    Handler::Tag(format!("drink:{id}:{ml}")),
                ),
                None => (
                    format!("{label}\n{}", words::water_other_meta(EN)),
                    Handler::Open(OTHER.to_owned()),
                ),
            };
            blocks::action(&mut b.sel, &format!("drink/{id}"), &label, icon, handler)
        })
        .collect();
        content.push(blocks::key_row(keys));
        if !day.rows.is_empty() {
            let rows = day.rows.iter().map(|drink| {
                let trash = item_menu::to_trash(&drink.id, false);
                let at = b.door.wall_time(&drink.at).unwrap_or_default();
                let row = format!("drink/{}", drink.id);
                let menu = ItemMenu::new(&mut b.sel, &format!("{row}/menu"), &drink.id)
                    .trash(trash.clone())
                    .build();
                blocks::still_row(&mut b.sel, &row, &said(b.door, drink.ml))
                    .trailing(&b.door.clock_at(&at), wire::RoomTone::Neutral)
                    .menu(menu)
                    .swipe(
                        &mut b.sel,
                        &format!("{row}/swipe"),
                        &shared::trash_move(EN),
                        trash,
                    )
                    .into_block()
            });
            let rows: Vec<_> = rows.collect();
            let mut section =
                blocks::section(&mut b.sel, "section/today", &words::when_today(EN)).blocks(rows);
            if day.next.is_some() {
                section = section.next_page(&mut b.sel, "section/today/next");
            }
            content.push(section.into_block());
        }
        if !week.is_empty() {
            let chart = week_chart(b, &week, &today, &self.point);
            content.push(
                blocks::section(&mut b.sel, "section/week", &words::water_week(EN))
                    .block(chart)
                    .into_block(),
            );
        }
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.max(PAGE) + PAGE;
        } else if let Some((size, ml)) = tag
            .strip_prefix("drink:")
            .and_then(|drink| drink.split_once(':'))
            && let Ok(ml) = ml.parse()
        {
            return log(e.door, size, ml).unwrap_or_else(|refused| Outcome::refuse(&refused.0));
        } else if let Input::Canvas(wire::room_canvas_event::Kind::ChartScrub(scrub)) = input {
            self.point.clone_from(&scrub.point_id);
        }
        Outcome::default()
    }
}

fn amount_field(b: &mut Build<'_>, name: &str, label: &str, initial: &str) -> form::Field {
    form::text(
        &mut b.sel,
        &mut b.ui.fields,
        name,
        label,
        wire::RoomTextKind::Number,
        initial,
        12,
    )
    .suffix(&typed_unit(b.door))
}

fn save(b: &mut Build<'_>, label: &str, dirty: bool) -> Save {
    Save::Explicit(form::explicit(
        &mut b.sel,
        Explicit {
            save_label: label,
            save: Handler::Tag("save".to_owned()),
            cancel_label: &shared::kit_cancel(EN),
            cancel: Handler::Back,
            save_enabled: true,
            dirty,
            drafted: false,
        },
    ))
}

#[derive(Default)]
struct SizesSheet {
    dirty: bool,
}

impl RoomScreen for SizesSheet {
    fn key(&self) -> String {
        SIZES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Sheet, SIZES).title(&words::water_sizes(EN));
        let kept = match sizes(b) {
            Ok(kept) => kept,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let (glass, bottle) = (
            typed_amount(b.door, kept.glass),
            typed_amount(b.door, kept.bottle),
        );
        let fields = vec![
            amount_field(b, "glass", &words::water_glass(EN), &glass).build(),
            amount_field(b, "bottle", &words::water_bottle(EN), &bottle).build(),
        ];
        let save = save(b, &shared::kit_save(EN), self.dirty);
        frame
            .ready(vec![form::form(fields, Vec::new(), save)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
        }
        if tag != "save" {
            return Outcome::default();
        }
        let glass = amount(&mut e.ui.fields, e.door, "glass");
        let bottle = amount(&mut e.ui.fields, e.door, "bottle");
        let (Some(glass), Some(bottle)) = (glass, bottle) else {
            return Outcome::default();
        };
        let kept = json!({ "v": 1, "glass_ml": glass, "bottle_ml": bottle });
        match e.door.device_put(SIZES_KEY, &kept.to_string()) {
            Ok(()) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Default)]
struct OtherSheet {
    dirty: bool,
}

impl RoomScreen for OtherSheet {
    fn key(&self) -> String {
        OTHER.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let field = amount_field(b, "amount", &words::water_amount(EN), "")
            .focused()
            .build();
        let save = save(b, &shared::kit_save(EN), self.dirty);
        room(wire::RoomKind::Sheet, OTHER)
            .title(&words::water_other_title(EN))
            .ready(vec![form::form(vec![field], Vec::new(), save)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
        }
        if !matches!(tag, "save" | "anyway") {
            return Outcome::default();
        }
        let Some(ml) = amount(&mut e.ui.fields, e.door, "amount") else {
            return Outcome::default();
        };
        let odd = values::odd(METRIC, ml as f64, None).then(|| values::Odd {
            name: words::water_title(EN),
            value: said(e.door, ml),
            why: values::Why::Unusual,
        });
        if tag == "save"
            && let Some(asked) = values::ask(odd.as_slice(), "anyway")
        {
            return asked;
        }
        match log(e.door, "other", ml) {
            Ok(done) => Outcome {
                nav: super::super::screen::Nav::Pop,
                ..done
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
