use super::*;
use crate::native::dates::Stamp;
use crate::native::door::{Call, Ran};
use centraid_domain::row::{Cell, Row as VaultRow};

struct EmptyDoor;

impl Door for EmptyDoor {
    fn table(&self, table: &str, _: &str, _: &str, _: &str) -> Result<Vec<VaultRow>, String> {
        if table != "vault" {
            return Ok(Vec::new());
        }
        Ok(vec![BTreeMap::from([
            ("id".to_owned(), Cell::Text("vault".to_owned())),
            ("self_id".to_owned(), Cell::Text("member".to_owned())),
            ("currency".to_owned(), Cell::Text("USD".to_owned())),
        ])])
    }

    fn table_where(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &[String],
    ) -> Result<Vec<VaultRow>, String> {
        Ok(Vec::new())
    }

    fn search(&self, _: &str, _: &str, _: usize) -> Result<Vec<centraid_search::Target>, String> {
        Ok(Vec::new())
    }

    fn act(&self, _: &Call, _: Value) -> Result<Ran, String> {
        Err("read-only test door".to_owned())
    }

    fn advance(&self) {}

    fn now_ms(&self) -> i64 {
        1_795_968_000_000
    }

    fn mint_id(&self) -> String {
        "unused".to_owned()
    }
}

fn session() -> Session {
    Session::with_door(
        Box::new(EmptyDoor),
        "2026-11-29T12:00".parse().unwrap(),
        "Member",
        Flags::default(),
    )
    .expect("test vault loads")
}

fn row(kind: Kind, id: &str, date: &str) -> Row {
    Row {
        kind,
        id: id.to_owned(),
        name: id.to_owned(),
        date: Some(Stamp::parse(date).unwrap()),
        fields: BTreeMap::new(),
        trashed: false,
        created: String::new(),
        updated: String::new(),
        extra: BTreeMap::new(),
    }
}

fn at(text: &str) -> Resolved {
    Resolved::At(text.parse().unwrap())
}

#[test]
fn scheduled_instants_stay_exact_while_record_timestamps_keep_day_part_normalization() {
    let mut session = session();
    for kind in [Kind::Event, Kind::Task] {
        session.world.rows.insert(
            (kind, "later".to_owned()),
            row(kind, "later", "2026-11-29T19:30:00"),
        );
        let selector = Selector {
            kinds: vec![kind],
            when: Some(at("2026-11-29T19:00")),
            ..Selector::default()
        };

        assert!(session.select(&selector).is_empty(), "{kind:?} is exact");
        assert!(
            session.part_of_day_reading(&selector).is_none(),
            "{kind:?} must not widen 19:00 to the evening"
        );
    }

    let note = row(Kind::Note, "note", "2026-11-29T19:30:00");
    let note_key = note.key();
    session.world.rows.insert(note_key.clone(), note);
    let selector = Selector {
        kinds: vec![Kind::Note],
        when: Some(at("2026-11-29T19:00")),
        ..Selector::default()
    };
    let (widened, rows, explanation) = session
        .part_of_day_reading(&selector)
        .expect("record timestamps retain the existing day-part fallback");
    assert_eq!(rows, vec![note_key]);
    assert_eq!(
        widened.when,
        Some(at("2026-11-29T19:00").part_of_day().unwrap().1)
    );
    assert_eq!(explanation, "note: read 19:00 as the evening");
}
