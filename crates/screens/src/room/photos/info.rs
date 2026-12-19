//! The panel Info opens under the photo: the caption field, when it was taken with its Adjust
//! link, the file name and the camera card.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;

use super::super::blocks;
use super::super::door::Door;
use super::super::form;
use super::super::organize;
use super::super::screen::Build;
use super::super::selector::Handler;
use super::{
    CaptureLocal, EN, camera, exact_location, format_bytes, format_name, short_day, stamp_date,
};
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

fn place_fact(
    b: &mut Build<'_>,
    id: &str,
    photo: &reads::PhotoDetail,
) -> Option<wire::RoomPhotoFact> {
    let (place_id, place_title) = (photo.place_id.as_deref()?, photo.place_title.as_deref()?);
    let locality = b
        .run(&reads::PLACE_BY_ID, &Args::new().text("id", place_id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .and_then(|place| place.locality)
        .map(|locality| locality.trim().to_owned())
        .filter(|locality| !locality.is_empty());
    let value = match locality {
        Some(locality) => format!("{place_title}, {locality}"),
        None => place_title.to_owned(),
    };
    let mut links = vec![
        link(
            b,
            "fact/place/change",
            &words::place_change(EN),
            Handler::Open(format!("photos/photo/{id}/place")),
        ),
        link(
            b,
            "fact/place/remove",
            &words::place_remove(EN),
            Handler::Tag("place:remove".to_owned()),
        ),
    ];
    if exact_location(photo.lat, photo.lon).is_some() {
        links.push(link(
            b,
            "fact/place/copy",
            &words::place_copy_exact(EN),
            Handler::Tag("place:copy".to_owned()),
        ));
    }
    Some(wire::RoomPhotoFact {
        icon: "MapPin".to_owned(),
        label: words::fact_place(EN),
        value,
        selector_id: b.sel.on(
            "fact/place",
            Handler::Open(format!("photos/place/{place_id}")),
        ),
        links,
        accent: true,
    })
}

fn link(b: &mut Build<'_>, id: &str, label: &str, handler: Handler) -> wire::RoomAction {
    let mut action = blocks::action(&mut b.sel, id, label, "", handler);
    action.link = true;
    action
}

fn album_fact(b: &mut Build<'_>, id: &str) -> Option<wire::RoomPhotoFact> {
    let albums = b
        .run(&reads::PHOTO_ALBUMS, &Args::new().text("id", id))
        .ok()?;
    if albums.rows.is_empty() {
        return None;
    }
    let titles: Vec<&str> = albums
        .rows
        .iter()
        .map(|album| album.title.as_str())
        .collect();
    Some(wire::RoomPhotoFact {
        icon: "Layers".to_owned(),
        label: words::fact_albums(EN),
        value: titles.join(" · "),
        selector_id: String::new(),
        links: Vec::new(),
        accent: false,
    })
}

pub(super) fn build(
    b: &mut Build<'_>,
    id: &str,
    photo: &reads::PhotoDetail,
    local: &CaptureLocal,
    open: bool,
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
    .compact()
    .build();
    let facts: Vec<wire::RoomPhotoFact> = if open {
        place_fact(b, id, photo)
            .into_iter()
            .chain(album_fact(b, id))
            .collect()
    } else {
        Vec::new()
    };
    let tags = if open {
        organize::tag_block(b, std::slice::from_ref(&id.to_owned()), false)
            .ok()
            .and_then(|block| match block.kind {
                Some(wire::room_block::Kind::Tags(tags)) => Some(tags),
                _ => None,
            })
    } else {
        None
    };
    wire::RoomPhotoInfo {
        facts,
        tags,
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
