//! What only a video has: the Trim tool, and the page while its new video is written.

use centraid_api_proto::core_v1 as wire;

use super::super::super::blocks;
use super::super::super::screen::Input;
use super::super::super::selector::{Handler, Sel};
use super::super::EN;
use super::super::edit::Original;
use super::super::edit::cut::{Cut, Handle, SHORTEST_MS, STEP_MS};
use super::super::edit::steps::Steps;
use super::super::format_duration;
use crate::strings::{fill, photo_editor as words};

const STEPS: [(&str, Handle, i64); 4] = [
    ("start-earlier", Handle::Start, -STEP_MS),
    ("start-later", Handle::Start, STEP_MS),
    ("end-earlier", Handle::End, -STEP_MS),
    ("end-later", Handle::End, STEP_MS),
];

fn clock(ms: u64) -> String {
    format_duration(Some(ms as f64 / 1000.0))
}

/// "11 seconds", "1 minute 5 seconds": the clock's time as a screen reader says it.
fn spoken(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    match (seconds / 60, seconds % 60) {
        (0, seconds) => words::trim_seconds(EN, seconds),
        (minutes, 0) => words::trim_minutes(EN, minutes),
        (minutes, seconds) => format!(
            "{} {}",
            words::trim_minutes(EN, minutes),
            words::trim_seconds(EN, seconds)
        ),
    }
}

fn step_name(id: &str) -> String {
    match id {
        "start-earlier" => words::trim_start_earlier(EN),
        "start-later" => words::trim_start_later(EN),
        "end-earlier" => words::trim_end_earlier(EN),
        _ => words::trim_end_later(EN),
    }
}

pub(super) fn sent(cut: Cut, original: &Original) -> Option<wire::RoomVideoCut> {
    let length = original.video?;
    let (start_ms, end_ms) = cut.span(length);
    Some(wire::RoomVideoCut {
        start_ms,
        end_ms,
        keep_sound: !cut.muted,
    })
}

pub(super) fn blocks(sel: &mut Sel, cut: Cut, original: &Original) -> Vec<wire::RoomBlock> {
    let length = original.video.unwrap_or_default();
    let (start_ms, end_ms) = cut.span(length);
    let [start_earlier, start_later, end_earlier, end_later] = STEPS.map(|(id, handle, by)| {
        let mut action = blocks::action(
            sel,
            &format!("edit/trim/{id}"),
            &step_name(id),
            if id.ends_with("later") {
                "Plus"
            } else {
                "Minus"
            },
            Handler::Tag(format!("trim:{id}")),
        );
        action.enabled = cut.can_step(handle, by, length);
        Some(action)
    });
    let kept_label = if length == 0 {
        String::new()
    } else {
        fill(
            &words::trim_kept(EN),
            &[
                ("kept", &clock(end_ms - start_ms)),
                ("length", &clock(length)),
            ],
        )
    };
    let strip = blocks::photo_crop(wire::RoomPhotoCrop {
        selector_id: blocks::canvas(sel, "edit/trim", "trim"),
        trim: Some(wire::RoomVideoTrim {
            length_ms: length,
            start_ms,
            end_ms,
            shortest_ms: SHORTEST_MS,
            start_label: clock(start_ms),
            end_label: clock(end_ms),
            kept_label,
            start_name: words::trim_start(EN),
            end_name: words::trim_end(EN),
            start_earlier,
            start_later,
            end_earlier,
            end_later,
            start_spoken: spoken(start_ms),
            end_spoken: spoken(end_ms),
        }),
        ..Default::default()
    });
    let mut out = vec![strip];
    if length > 0 && length <= SHORTEST_MS {
        out.push(blocks::footer(&words::trim_too_short(EN)));
    }
    if !original.silent {
        out.push(
            blocks::still_row(sel, "edit/sound-row", &words::trim_sound(EN))
                .toggle_key(
                    sel,
                    "edit/sound",
                    !cut.muted,
                    Handler::Tag("sound".to_owned()),
                )
                .boxed("card")
                .into_block(),
        );
    }
    out
}

/// Whether the event was the Trim tool's.
pub(super) fn on(steps: &mut Steps<Cut>, original: &Original, tag: &str, input: &Input) -> bool {
    use wire::room_canvas_event::Kind as Canvas;
    let length = original.video.unwrap_or_default();
    match (tag, input) {
        ("trim", Input::Canvas(Canvas::VideoTrimmed(sent))) => {
            steps.moving(tag, |cut| cut.drag(sent.start_ms, sent.end_ms, length));
            if !sent.moving {
                steps.settle();
            }
        }
        ("sound", _) => steps.change(|cut| cut.muted = !cut.muted),
        _ => {
            let Some((_, handle, by)) = tag
                .strip_prefix("trim:")
                .and_then(|id| STEPS.iter().find(|(name, ..)| *name == id))
            else {
                return false;
            };
            steps.change(|cut| cut.step(*handle, *by, length));
        }
    }
    true
}

pub(super) fn saving(sel: &mut Sel, permille: u32) -> Vec<wire::RoomBlock> {
    let stop = blocks::action(
        sel,
        "edit/stop",
        &words::edit_stop(EN),
        "",
        Handler::Tag("stop".to_owned()),
    );
    vec![
        blocks::progress(
            &words::edit_saving_video(EN),
            u64::from(permille),
            1000,
            &fill(
                &words::edit_saving_share(EN),
                &[("n", &(permille / 10).to_string())],
            ),
            Some(stop),
        ),
        blocks::footer(&words::edit_saving_open(EN)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_said_as_it_is_shown() {
        for (ms, shown, said) in [
            (0, "0:00", "0 seconds"),
            (1_000, "0:01", "1 second"),
            (59_499, "0:59", "59 seconds"),
            (59_500, "1:00", "1 minute"),
            (125_000, "2:05", "2 minutes 5 seconds"),
        ] {
            assert_eq!((clock(ms).as_str(), spoken(ms).as_str()), (shown, said));
        }
    }
}
