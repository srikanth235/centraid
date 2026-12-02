//! Locker home's category grid (`Locker.dc.html`): All, Codes, Cards, Wi‑Fi and Trash with their
//! counts, drawn by the shared `RoomCategoryGrid`.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::locker::LockerCounts;

use super::selector::{Handler, Sel};
use crate::strings::{Locale, fill, locker as words};

fn tile(
    sel: &mut Sel,
    locale: Locale,
    key: &str,
    label: String,
    count: i64,
    (icon, hue): (&str, &str),
    handler: Handler,
) -> wire::RoomCategoryTile {
    let count_label = count.max(0).to_string();
    wire::RoomCategoryTile {
        selector_id: sel.on(format!("tile/{key}"), handler),
        a11y_label: fill(
            &words::tile_said(locale),
            &[("label", &label), ("count", &count_label)],
        ),
        label,
        count_label,
        glyph: Some(wire::RoomGlyph {
            icon: icon.to_owned(),
            hue_key: hue.to_owned(),
            tinted: false,
        }),
        trailing: String::new(),
    }
}

#[must_use]
pub fn grid(sel: &mut Sel, locale: Locale, counts: LockerCounts, trash: &str) -> wire::RoomBlock {
    let tiles = vec![
        tile(
            sel,
            locale,
            "all",
            words::tile_all(locale),
            counts.all,
            ("Key", "blue"),
            Handler::Tag("type:all".to_owned()),
        ),
        tile(
            sel,
            locale,
            "codes",
            words::tile_codes(locale),
            counts.codes,
            ("Digits", "green"),
            Handler::Tag("type:codes".to_owned()),
        ),
        tile(
            sel,
            locale,
            "cards",
            words::tile_cards(locale),
            counts.cards,
            ("Receipt", "violet"),
            Handler::Tag("type:card".to_owned()),
        ),
        tile(
            sel,
            locale,
            "wifi",
            words::tile_wifi(locale),
            counts.wifi,
            ("Wifi", "petrol"),
            Handler::Tag("type:wifi".to_owned()),
        ),
        tile(
            sel,
            locale,
            "trash",
            words::tile_trash(locale),
            counts.trash,
            ("Trash", "graphite"),
            Handler::Open(trash.to_owned()),
        ),
    ];
    super::blocks::block(wire::room_block::Kind::CategoryGrid(
        wire::RoomCategoryGrid {
            tiles,
            bar: None,
            card: true,
        },
    ))
}
