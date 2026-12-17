//! THE DEEP LINK (app-plane §10, D4): `centraid://open/<kind>/<id>`. A notification, a widget and
//! a shared link name an item this way and nothing else; no route rides in a payload.

use centraid_domain::KINDS;

/// A link that names an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub kind: String,
    pub id: String,
    /// The app whose module declares the kind.
    pub app: &'static str,
    /// Optional original vault identity carried by a Core-generated notification/widget URL.
    pub owner_vault_id: Option<String>,
}

impl Open {
    /// The room key that shows it: `<kind>/<id>`.
    #[must_use]
    pub fn room_key(&self) -> String {
        format!("{}/{}", self.kind, self.id)
    }

    pub fn route_key(&self) -> Result<String, Refused> {
        if self.kind == "backup" && self.id.is_empty() {
            return Ok("backup".to_owned());
        }
        if self.kind == "health" && self.id.is_empty() {
            return Ok("health".to_owned());
        }
        let route = match self.kind.as_str() {
            "person" => "person",
            "event" => "calendar/event",
            "calendar" => "calendar/calendar",
            "task" if self.id == "new" => {
                self.owner_vault_id.as_ref().ok_or(Refused::BadOwner)?;
                return Ok("reminders/inbox/new".to_owned());
            }
            "task" => "reminders/task",
            "task_list" => "reminders/list",
            "txn" => "money/txn",
            "account" => "money/account",
            "note" => "notes/note",
            "notebook" => "notes/notebook",
            "document" => "docs/doc",
            "folder" => "docs/folder",
            "photo" => "photos/photo",
            "album" => "photos/album",
            "place" => "photos/place",
            "workout" => "health/workout",
            "locker_item" => "locker/item",
            _ => return Err(Refused::NoRoom(self.kind.clone())),
        };
        Ok(format!("{route}/{}", self.id))
    }

    #[must_use]
    pub fn url(&self) -> String {
        let suffix = self
            .owner_vault_id
            .as_deref()
            .map_or_else(String::new, |owner| {
                format!("?owner_vault_id={}", encode_query(owner))
            });
        if self.kind == "health" && self.id.is_empty() {
            return format!("centraid://open/health{suffix}");
        }
        format!("centraid://open/{}/{}{suffix}", self.kind, self.id)
    }
}

fn encode_query(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn decode_query(value: &str) -> Result<String, Refused> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let Some(hex) = bytes.get(at + 1..at + 3) else {
                return Err(Refused::BadOwner);
            };
            let hex = std::str::from_utf8(hex).map_err(|_| Refused::BadOwner)?;
            decoded.push(u8::from_str_radix(hex, 16).map_err(|_| Refused::BadOwner)?);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    let decoded = String::from_utf8(decoded).map_err(|_| Refused::BadOwner)?;
    if decoded.is_empty() {
        return Err(Refused::BadOwner);
    }
    Ok(decoded)
}

/// Why a link is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    NotOurs,
    NotOpen,
    UnknownKind(String),
    BadId,
    BadOwner,
    NoRoom(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotOurs => f.write_str("not a centraid link"),
            Self::NotOpen => f.write_str("not an open link"),
            Self::UnknownKind(kind) => write!(f, "no kind `{kind}`"),
            Self::BadId => f.write_str("the id is not an id"),
            Self::BadOwner => f.write_str("the owner is not valid"),
            Self::NoRoom(kind) => write!(f, "no room opens `{kind}`"),
        }
    }
}

impl std::error::Error for Refused {}

fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Parse a link.
///
/// # Errors
/// What the link is instead of an open link on a known kind and a well-formed id.
pub fn parse(url: &str) -> Result<Open, Refused> {
    let rest = url.strip_prefix("centraid://").ok_or(Refused::NotOurs)?;
    let (path, query) = rest.split_once('?').map_or((rest, ""), |(path, tail)| {
        (path, tail.split('#').next().unwrap_or_default())
    });
    let mut owner_vault_id = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "owner_vault_id" {
            if owner_vault_id.is_some() {
                return Err(Refused::BadOwner);
            }
            owner_vault_id = Some(decode_query(value)?);
        }
    }
    let rest = path.split('#').next().unwrap_or_default();
    let mut parts = rest.split('/');
    if parts.next() != Some("open") {
        return Err(Refused::NotOpen);
    }
    let kind = parts.next().unwrap_or_default();
    let id = parts.next().unwrap_or_default();
    if parts.next().is_some() {
        return Err(Refused::BadId);
    }
    if kind == "health" && id.is_empty() {
        return Ok(Open {
            kind: "health".to_owned(),
            id: String::new(),
            app: "health",
            owner_vault_id,
        });
    }
    if kind == "backup" && id.is_empty() {
        return Ok(Open {
            kind: "backup".to_owned(),
            id: String::new(),
            app: "backup",
            owner_vault_id,
        });
    }
    let decl = KINDS
        .iter()
        .find(|decl| decl.id == kind)
        .ok_or_else(|| Refused::UnknownKind(kind.to_owned()))?;
    if !is_id(id) {
        return Err(Refused::BadId);
    }
    Ok(Open {
        kind: kind.to_owned(),
        id: id.to_owned(),
        app: decl.app,
        owner_vault_id,
    })
}

/// The link for an item.
#[must_use]
pub fn link(kind: &str, id: &str) -> String {
    format!("centraid://open/{kind}/{id}")
}

/// A Rust-generated item link bound to the vault that produced its content.
#[must_use]
pub fn link_owned(kind: &str, id: &str, owner_vault_id: &str) -> String {
    format!(
        "{}?owner_vault_id={}",
        link(kind, id),
        encode_query(owner_vault_id)
    )
}

/// The registered Health home room, used as the tap target for its summary widget.
#[must_use]
pub fn health_home() -> String {
    "centraid://open/health".to_owned()
}

/// Health widget tap target bound to the vault that produced the snapshot.
#[must_use]
pub fn health_home_owned(owner_vault_id: &str) -> String {
    format!(
        "{}?owner_vault_id={}",
        health_home(),
        encode_query(owner_vault_id)
    )
}

/// The Backup home room, used by the Core-owned stale-backup notification.
#[must_use]
pub fn backup_home_owned(owner_vault_id: &str) -> String {
    format!(
        "centraid://open/backup?owner_vault_id={}",
        encode_query(owner_vault_id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar_resolves_entity_to_its_app_route() {
        let parsed = parse("centraid://open/event/event-1").expect("valid item URL");
        assert_eq!(parsed.route_key(), Ok("calendar/event/event-1".to_owned()));
        assert_eq!(parsed.url(), "centraid://open/event/event-1");
    }

    #[test]
    fn routes_are_named_by_each_registered_detail_room() {
        for (kind, route) in [
            ("person", "person"),
            ("event", "calendar/event"),
            ("calendar", "calendar/calendar"),
            ("task", "reminders/task"),
            ("task_list", "reminders/list"),
            ("txn", "money/txn"),
            ("account", "money/account"),
            ("note", "notes/note"),
            ("notebook", "notes/notebook"),
            ("document", "docs/doc"),
            ("folder", "docs/folder"),
            ("photo", "photos/photo"),
            ("album", "photos/album"),
            ("place", "photos/place"),
            ("workout", "health/workout"),
            ("locker_item", "locker/item"),
        ] {
            let open = Open {
                kind: kind.to_owned(),
                id: "item-1".to_owned(),
                app: "unused",
                owner_vault_id: None,
            };
            assert_eq!(open.route_key(), Ok(format!("{route}/item-1")));
        }
    }

    #[test]
    fn grammar_rejects_unknown_or_extra_path_parts() {
        assert!(matches!(
            parse("centraid://open/not_a_kind/item"),
            Err(Refused::UnknownKind(_))
        ));
        assert_eq!(
            parse("centraid://open/event/event-1/edit"),
            Err(Refused::BadId)
        );
        assert_eq!(
            parse("centraid://open/reading/item-1")
                .expect("reading is a kind")
                .route_key(),
            Err(Refused::NoRoom("reading".to_owned()))
        );
    }

    #[test]
    fn health_home_is_a_canonical_app_root_target() {
        let open = parse(&health_home()).expect("Health home link");
        assert_eq!(open.app, "health");
        assert_eq!(open.route_key(), Ok("health".to_owned()));
        assert_eq!(open.url(), "centraid://open/health");
    }

    #[test]
    fn generated_links_preserve_the_original_vault_owner() {
        let url = link_owned("event", "event-1", "vault id/1");
        assert_eq!(
            url,
            "centraid://open/event/event-1?owner_vault_id=vault%20id%2F1"
        );
        let parsed = parse(&url).expect("owned deep link");
        assert_eq!(parsed.owner_vault_id.as_deref(), Some("vault id/1"));
        assert_eq!(parsed.url(), url);
        assert_eq!(
            parse("centraid://open/event/event-1?owner_vault_id=bad%2"),
            Err(Refused::BadOwner)
        );
        assert_eq!(
            parse("centraid://open/event/event-1?owner_vault_id=a&owner_vault_id=b"),
            Err(Refused::BadOwner)
        );
    }
}
