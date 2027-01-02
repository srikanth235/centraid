//! A person's picture on every avatar of a room. An avatar is drawn with its person's id where its
//! picture goes; once the room is built, one read names the pictures of everyone in it.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{people, photos};
use wire::room_block::Kind;

use super::door::Door;

fn face(mark: &mut Option<wire::RoomMark>) -> Option<&mut wire::RoomInitials> {
    match mark.as_mut()?.kind.as_mut()? {
        wire::room_mark::Kind::Initials(face) => pictured(Some(face)),
        _ => None,
    }
}

fn pictured(face: Option<&mut wire::RoomInitials>) -> Option<&mut wire::RoomInitials> {
    face.filter(|face| !face.photo.is_empty())
}

fn faces<'a>(blocks: &'a mut [wire::RoomBlock], found: &mut Vec<&'a mut wire::RoomInitials>) {
    for block in blocks {
        match &mut block.kind {
            Some(Kind::Row(row)) => found.extend(face(&mut row.mark)),
            Some(Kind::Hero(hero)) => {
                found.extend(face(&mut hero.mark));
                found.extend(face(&mut hero.joined_mark));
            }
            Some(Kind::Prose(prose)) => found.extend(face(&mut prose.mark)),
            Some(Kind::Choice(choice)) => found.extend(face(&mut choice.mark)),
            Some(Kind::Trash(trash)) => {
                found.extend(trash.rows.iter_mut().filter_map(|row| face(&mut row.mark)));
            }
            Some(Kind::Section(section)) => faces(&mut section.blocks, found),
            Some(Kind::NoteEditor(editor)) => faces(&mut editor.details, found),
            Some(Kind::ChatThread(thread)) => {
                for message in &mut thread.messages {
                    if let Some(reply) = &mut message.reply {
                        found.extend(pictured(reply.face.as_mut()));
                        found.extend(reply.rows.iter_mut().filter_map(|row| face(&mut row.mark)));
                        let faces = reply.faces.iter_mut();
                        found.extend(faces.filter_map(|one| pictured(one.initials.as_mut())));
                    }
                    if let Some(change) = &mut message.change {
                        found.extend(change.rows.iter_mut().filter_map(|row| face(&mut row.mark)));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether the room shows anyone, so whether it follows their pictures.
pub(super) fn fill(room: &mut wire::Room, door: &dyn Door) -> bool {
    let mut found = Vec::new();
    if let Some(wire::room::State::Ready(ready)) = room.state.as_mut() {
        faces(&mut ready.blocks, &mut found);
    }
    if found.is_empty() {
        return false;
    }
    let mut people: Vec<String> = found.iter().map(|face| face.photo.clone()).collect();
    people.sort_unstable();
    people.dedup();
    let held = held(door, &people);
    let mut shown = Vec::new();
    for face in found {
        face.photo = held.get(&face.photo).cloned().unwrap_or_default();
        if !face.photo.is_empty() && !shown.contains(&face.photo) {
            shown.push(face.photo.clone());
        }
    }
    room.avatars = shown;
    true
}

fn held(door: &dyn Door, people: &[String]) -> BTreeMap<String, String> {
    let mut held = BTreeMap::new();
    let Ok(reader) = door.reader() else {
        return held;
    };
    for page in people.chunks(photos::TILES_AT_ONCE) {
        if let Ok(answer) = reader.run(&people::AVATARS, &photos::tiles_of(page)) {
            let named = answer.rows.into_iter();
            held.extend(named.filter_map(|(id, hash)| Some((id, hash?))));
        }
    }
    held
}
