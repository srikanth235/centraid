//! The panel Info opens under the photo: the caption field, when it was taken with its Adjust
//! link, the file name and the camera card.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;

use super::super::blocks;
use super::super::door::Door;
use super::super::form;
use super::super::screen::Build;
use super::super::selector::Handler;
use super::{CaptureLocal, EN, camera, format_bytes, format_name, short_day, stamp_date};
use crate::kit::civil;
use crate::strings::{fill, photos as words};

pub(super) const CAPTION: &str = "caption";
const MAX_CAPTION_CHARS: usize = 500;

fn when_line(door: &dyn Door, local: &CaptureLocal) -> String {
    let day = short_day(&local.stamp);
    let date = match (civil::day_of_month_of(day), day.get(..4)) {
        (Some(_), Some(year)) => format!("{} {year}", civil::short_date(EN, day)),
        _ => stamp_date(day),
    };
    [
        civil::weekday_full(EN, day),
        date,
        door.clock_at(&local.stamp),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn badge_label(media_type: &str) -> String {
    match format_name(media_type).as_str() {
        "HEIC" => "HEIF".to_owned(),
        other => other.to_owned(),
    }
}

fn badge(photo: &reads::PhotoDetail) -> String {
    let primary = badge_label(&photo.media_type);
    if photo
        .companion_blob
        .as_deref()
        .is_none_or(|blob| blob.is_empty())
    {
        return primary;
    }
    let companion = photo
        .companion_media_type
        .as_deref()
        .filter(|m| !m.is_empty())
        .map(badge_label)
        .unwrap_or_else(|| "RAW".to_owned());
    if companion == primary {
        primary
    } else {
        format!("{primary} + {companion}")
    }
}

fn size_line(photo: &reads::PhotoDetail) -> String {
    let mut parts = Vec::new();
    if let (Some(w), Some(h)) = (photo.width, photo.height) {
        let megapixels = (w.max(0) * h.max(0) + 500_000) / 1_000_000;
        if megapixels > 0 {
            parts.push(fill(
                &words::spec_megapixels(EN),
                &[("n", &megapixels.to_string())],
            ));
        }
        parts.push(format!("{w} × {h}"));
    }
    parts.push(format_bytes(photo.size));
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

pub(super) fn build(
    b: &mut Build<'_>,
    id: &str,
    photo: &reads::PhotoDetail,
    local: &CaptureLocal,
) -> wire::RoomPhotoInfo {
    let camera = camera::read(photo.exif.as_deref());
    let caption = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        CAPTION,
        "",
        wire::RoomTextKind::Paragraph,
        &photo.title,
        MAX_CAPTION_CHARS,
    )
    .hint(&words::caption_field(EN))
    .build();
    wire::RoomPhotoInfo {
        caption: Some(caption),
        when_line: when_line(b.door, local),
        adjust: Some(blocks::action(
            &mut b.sel,
            "fact/when",
            &words::when_adjust(EN),
            "Pencil",
            Handler::Open(format!("photos/photo/{id}/when")),
        )),
        file_name: camera.file_name,
        camera: Some(wire::RoomPhotoCamera {
            model: camera.model,
            format: badge(photo),
            lens: camera.lens,
            size_line: size_line(photo),
            exposure: camera.exposure,
        }),
    }
}
