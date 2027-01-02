//! Everything on the phone as one archive (#1185): `vault.export_all` streams a zip with one
//! folder per app, ordinary app-export text is exact, My card is included (a journal entry is a
//! note, so it is under `Notes/`), originals are byte for byte, Locker is not in it anywhere (and
//! the export reads no Locker table), and it writes nothing to the vault.

use crate::common;

use base64::Engine as _;
use centraid_vault::portable::zip::stored_entries;
use centraid_vault::{Command, CommandStatus, Principal};
use serde_json::{Value, json};

use common::locker;

/// The shared world (with a content store), and the verbs this file leans on.
struct World {
    inner: common::world::World,
}

impl std::ops::Deref for World {
    type Target = common::world::World;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl World {
    fn new() -> Self {
        Self {
            inner: locker::world("export-all"),
        }
    }

    fn world(&self) -> &common::world::World {
        &self.inner
    }

    fn run(&self, name: &str, input: Value) -> centraid_vault::CommandOutcome {
        self.scratch
            .vault
            .execute(
                &self.registry,
                &Principal::owner("phone"),
                &Command::new(name, input),
            )
            .unwrap_or_else(|error| panic!("`{name}`: {error}"))
    }

    fn ok(&self, name: &str, input: Value) -> Value {
        let outcome = self.run(name, input);
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            outcome.detail
        );
        outcome.output
    }

    fn id(&self, name: &str, input: Value) -> String {
        self.ok(name, input)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    }

    fn stage(&self, bytes: &[u8]) -> String {
        let hash = self
            .scratch
            .vault
            .blobs()
            .expect("a store")
            .put(bytes)
            .expect("stored");
        self.ok("blob.stage", json!({ "hash": hash, "size": bytes.len() }));
        hash
    }

    /// The bytes an app's own export command answered in `content`.
    fn content(&self, name: &str, input: Value) -> Vec<u8> {
        let out = self.ok(name, input);
        base64::engine::general_purpose::STANDARD
            .decode(out["content"].as_str().expect("content"))
            .expect("base64")
    }

    fn all(&self) -> (Value, Vec<(String, Vec<u8>)>) {
        let out = self.ok("vault.export_all", json!({}));
        let bytes = std::fs::read(out["path"].as_str().expect("a path")).expect("the staged file");
        (out, stored_entries(&bytes).expect("a zip"))
    }

    fn writes(&self) -> i64 {
        self.scratch
            .vault
            .read(|c| Ok(c.query_row("SELECT writes FROM vault", [], |r| r.get(0))?))
            .expect("a row")
    }
}

fn find<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    entries
        .iter()
        .find(|(each, _)| each == name)
        .unwrap_or_else(|| panic!("{name} is in the archive"))
        .1
        .as_slice()
}

fn has_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// A vault with something in every app, and a Locker item with distinctive secrets.
fn seeded() -> (World, Vec<u8>, Vec<u8>) {
    let w = World::new();
    let book = w.id(
        "container.add",
        json!({ "kind": "notebook", "title": "Ideas" }),
    );
    w.ok(
        "note.add",
        json!({ "title": "Boat", "body": "Plans for a boat #sea", "parent_id": book }),
    );
    w.ok("note.add", json!({ "title": "Loose", "body": "No book" }));
    w.ok(
        "note.add",
        json!({ "title": "Grateful", "body": "A quiet day by the sea.", "journal_on": "2026-03-04" }),
    );
    w.ok("person.add", json!({ "title": "Maya Rao" }));
    w.ok(
        "event.add",
        json!({ "title": "Review", "starts": "2026-03-03T10:00" }),
    );
    w.ok(
        "task.add",
        json!({ "title": "Buy milk", "due": "2026-03-05" }),
    );
    let account = w.id(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    );
    w.ok(
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-03-01", "amount": "4.50", "flow": "out", "title": "Cafe" }),
    );
    w.ok(
        "measurement.add",
        json!({ "day": "2026-03-01", "metric": "steps", "value": 7500 }),
    );
    w.ok(
        "workout.add",
        json!({ "kind": "run", "starts": "2026-03-04", "moving_s": 1_800 }),
    );
    w.ok(
        "measurement.add",
        json!({ "metric": "weight_kg", "at": "2026-03-04T07:00:00Z", "value": 72.4 }),
    );

    let folder = w.id(
        "container.add",
        json!({ "kind": "folder", "title": "Taxes" }),
    );
    let pdf: Vec<u8> = (0..200_000_u32).map(|n| (n % 253) as u8).collect();
    let hash = w.stage(&pdf);
    w.ok(
        "document.add",
        json!({ "title": "Receipt.pdf", "blob": hash, "media_type": "application/pdf",
                "parent_id": folder }),
    );
    let jpg: Vec<u8> = (0..70_000_u32).map(|n| (n % 241) as u8).collect();
    let hash = w.stage(&jpg);
    w.ok(
        "photo.add",
        json!({ "blob": hash, "media_type": "image/jpeg",
                "taken_at": "2025-07-01T10:00:00.000Z", "offset_min": 0 }),
    );
    // A photograph whose bytes never arrived is counted, not written.
    let far = centraid_vault::blob::content_digest(b"far away");
    w.scratch
        .vault
        .blobs()
        .expect("a store")
        .put(b"far away")
        .expect("staged for the add command");
    w.ok("blob.stage", json!({ "hash": far, "size": 8 }));
    w.ok(
        "photo.add",
        json!({ "blob": far, "media_type": "image/jpeg",
                "taken_at": "2025-07-02T10:00:00.000Z", "offset_min": 0 }),
    );
    w.scratch
        .vault
        .blobs()
        .expect("a store")
        .remove(&far)
        .expect("the unavailable original is removed after the photo is filed");

    let item = locker::item_id(w.world());
    locker::add(
        w.world(),
        &item,
        "login",
        "ZQXVAULTBANKZQX",
        vec![
            locker::plain("username", "ZQXUSERNAMEZQX"),
            locker::secret(w.world(), &item, "notes", "ZQXNOTESZQX"),
        ],
    );
    (w, pdf, jpg)
}

#[test]
fn every_app_has_its_folder_the_text_is_each_apps_own_export_and_the_originals_are_exact() {
    let (w, pdf, jpg) = seeded();
    let before = w.writes();
    let (out, entries) = w.all();
    assert_eq!(w.writes(), before, "an export writes nothing");

    assert_eq!(out["media_type"], "application/zip");
    assert!(
        out["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("Centraid export ") && name.ends_with(".zip"))
    );
    assert_eq!(out["missing"], 1, "the photograph whose bytes are not here");
    assert_eq!(
        out["left_out"],
        json!([{ "name": "Photos/2025/2025-07-02 100000.jpg", "why": "not on this phone" }]),
        "and it is named"
    );

    let mut names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "Calendar/calendar.ics",
            "Connections.json",
            "Docs/Taxes/Receipt.pdf",
            "Health/Daily totals.csv",
            "Health/Readings.csv",
            "Health/Workouts.csv",
            "Left out.txt",
            "Money/ledger.json",
            "Money/transactions.csv",
            "Notes/Grateful.md",
            "Notes/Ideas/Boat.md",
            "Notes/Loose.md",
            "People/people.vcf",
            "Photos/2025/2025-07-01 100000.jpg",
            "README.txt",
            "Reminders/reminders.ics",
        ]
    );
    assert_eq!(
        out["count"], 14,
        "every file but the README and the left-out note"
    );

    // The journal entry is a note: its words and its day are in the Markdown.
    assert!(has_bytes(
        find(&entries, "Notes/Grateful.md"),
        b"A quiet day by the sea."
    ));
    assert!(has_bytes(
        find(&entries, "Notes/Grateful.md"),
        b"2026-03-04"
    ));

    // The text files are what each app's own export saves, byte for byte.
    let per_app_people = w.content("person.export_vcf", json!({}));
    let self_name: String = w
        .scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT e.title FROM entity e WHERE e.id = (SELECT self_id FROM vault)",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("the member's card");
    assert!(has_bytes(
        find(&entries, "People/people.vcf"),
        self_name.as_bytes()
    ));
    let cards = |bytes: &[u8]| {
        bytes
            .windows(b"BEGIN:VCARD".len())
            .filter(|window| *window == b"BEGIN:VCARD")
            .count()
    };
    assert_eq!(
        cards(find(&entries, "People/people.vcf")),
        cards(&per_app_people) + 1,
        "the aggregate holds the same cards plus My card"
    );
    assert!(
        !has_bytes(&per_app_people, self_name.as_bytes()),
        "the standalone People export keeps its existing self-card exclusion"
    );
    for (path, command, input) in [
        ("Calendar/calendar.ics", "event.export_ics", json!({})),
        ("Reminders/reminders.ics", "task.export_ics", json!({})),
        ("Money/transactions.csv", "txn.export_csv", json!({})),
        (
            "Health/Daily totals.csv",
            "health.export_csv",
            json!({ "what": "measurements" }),
        ),
        (
            "Health/Workouts.csv",
            "health.export_csv",
            json!({ "what": "workouts" }),
        ),
        (
            "Health/Readings.csv",
            "health.export_csv",
            json!({ "what": "readings" }),
        ),
    ] {
        assert_eq!(
            find(&entries, path),
            w.content(command, input),
            "{path} is `{command}`'s own file"
        );
    }
    let notes = stored_entries(&w.content("note.export", json!({}))).expect("a zip");
    assert_eq!(notes.len(), 3);
    for (path, bytes) in &notes {
        assert_eq!(find(&entries, &format!("Notes/{path}")), bytes.as_slice());
    }

    // The originals are exact.
    assert_eq!(find(&entries, "Docs/Taxes/Receipt.pdf"), pdf.as_slice());
    assert_eq!(
        find(&entries, "Photos/2025/2025-07-01 100000.jpg"),
        jpg.as_slice()
    );

    let readme = String::from_utf8_lossy(find(&entries, "README.txt")).into_owned();
    assert!(readme.contains("Locker is not here"));
    assert!(readme.contains("Left out.txt"));
    assert!(readme.contains("ledger.json"));
    let ledger: Value = serde_json::from_slice(find(&entries, "Money/ledger.json")).expect("json");
    assert_eq!(ledger["schema"], "centraid.money.v1");
    assert_eq!(ledger["accounts"].as_array().map(Vec::len), Some(1));
    assert_eq!(ledger["txns"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        String::from_utf8_lossy(find(&entries, "Left out.txt")),
        "These originals could not be included in this archive.\n\nPhotos/2025/2025-07-02 100000.jpg (not on this phone)\n"
    );
}

#[test]
fn health_csv_is_personal_and_the_archive_separates_each_person_even_with_equal_names() {
    let w = World::new();
    let record = |person: Option<&str>, steps: i64, weight: i64| {
        for mut input in [
            json!({"day":"2026-03-04","metric":"steps","value":steps}),
            json!({"at":"2026-03-04T07:00:00Z","metric":"weight_kg","value":weight}),
        ] {
            if let Some(id) = person {
                input["person_id"] = json!(id);
            }
            w.ok("measurement.add", input);
        }
    };
    record(None, 1550, 60);
    let first = w.id("person.add", json!({"title":"Sam"}));
    let second = w.id("person.add", json!({"title":"Sam"}));
    record(Some(&first), 777, 70);
    record(Some(&second), 888, 80);
    let daily = json!({"what":"measurements"});
    let readings = json!({"what":"readings"});
    let mine = || {
        let totals = w.content("health.export_csv", daily.clone());
        let weights = w.content("health.export_csv", readings.clone());
        assert_eq!(
            totals,
            w.content(
                "health.export_csv",
                json!({"what":"measurements","metric":"steps"})
            )
        );
        assert_eq!(
            weights,
            w.content(
                "health.export_csv",
                json!({"what":"readings","metric":"weight_kg"})
            )
        );
        assert_eq!(
            totals,
            b"Date,Metric,Value,Unit\r\n2026-03-04,Steps,1550,count\r\n"
        );
        let text = std::str::from_utf8(&weights).expect("weight csv");
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(",60,,kg,"));
        (totals, weights)
    };
    let (totals, weights) = mine();
    let (_, files) = w.all();
    assert_eq!(find(&files, "Health/Daily totals.csv"), totals);
    assert_eq!(find(&files, "Health/Readings.csv"), weights);
    for (id, steps, weight) in [(&first, 777, 70), (&second, 888, 80)] {
        let dir = format!("Health/People/Sam ({id})");
        for (file, needle) in [
            ("Daily totals", format!(",{steps},count")),
            ("Readings", format!(",{weight},,kg,")),
        ] {
            let text =
                std::str::from_utf8(find(&files, &format!("{dir}/{file}.csv"))).expect("csv");
            assert_eq!(text.lines().count(), 2);
            assert!(text.contains(&needle), "{text}");
        }
    }
    w.ok("entity.trash", json!({"id":first}));
    let (_, live) = w.all();
    assert!(!live.iter().any(|(name, _)| name.contains(&first)));
    assert!(live.iter().any(|(name, _)| name.contains(&second)));
    assert_eq!(mine(), (totals, weights));
}

#[test]
fn nothing_of_lockers_is_anywhere_in_the_archive() {
    let (w, _, _) = seeded();
    let (out, _) = w.all();
    let bytes = std::fs::read(out["path"].as_str().expect("a path")).expect("the file");
    for secret in ["ZQXVAULTBANKZQX", "ZQXUSERNAMEZQX", "ZQXNOTESZQX"] {
        assert!(
            !has_bytes(&bytes, secret.as_bytes()),
            "{secret} is Locker's and must not leave in the whole-vault archive"
        );
    }
}

/// The proof that Locker is not in it is not only that its words are absent: the export never
/// reads a Locker table. SQLite names every table a statement reads at prepare, so the
/// authorizer sees each one; the snapshot is taken on a read-only connection under it.
#[test]
fn the_export_reads_no_locker_table() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, Mutex};

    let (w, _, _) = seeded();
    let locker_tables: Vec<String> = w
        .scratch
        .vault
        .read(|c| {
            let mut statement = c.prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'locker\\_%' ESCAPE '\\'",
            )?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("the tables");
    assert!(
        locker_tables.len() >= 4,
        "the Locker tables exist to be left alone: {locker_tables:?}"
    );

    let read = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut connection = rusqlite::Connection::open_with_flags(
        w.scratch.vault.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("a second reader");
    let seen = Arc::clone(&read);
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            if let AuthAction::Read { table_name, .. } = context.action {
                seen.lock().expect("a list").push(table_name.to_owned());
            }
            Authorization::Allow
        }))
        .expect("the authorizer");
    let snapshot = centraid_vault::commands::vault_export::VaultExportSnapshot::capture(
        &connection,
        w.scratch.vault.blobs().expect("a store"),
    )
    .expect("the snapshot");
    drop(snapshot);
    let read = read.lock().expect("a list").clone();
    assert!(
        read.iter().any(|table| table == "entity"),
        "the authorizer saw the export's reads: {read:?}"
    );
    for table in &locker_tables {
        assert!(
            !read.contains(table),
            "`{table}` is Locker's and the export must not read it"
        );
    }
}

#[test]
fn an_empty_vault_still_makes_an_archive_and_a_second_export_replaces_the_first() {
    let w = World::new();
    let (first, entries) = w.all();
    assert_eq!(first["count"], 8);
    assert!(entries.iter().any(|(name, _)| name == "README.txt"));
    let (second, _) = w.all();
    assert_eq!(first["path"], second["path"]);
}

impl World {
    fn note_with_asset(&self, title: &str, name: &str, bytes: &[u8]) -> (String, String) {
        let id = self.id(
            "note.add",
            json!({ "title": title, "body": "see the picture" }),
        );
        let hash = self.stage(bytes);
        self.ok(
            "note.asset_add",
            json!({ "id": id, "blob": hash, "name": name, "media_type": "image/png" }),
        );
        (id, hash)
    }
}

#[test]
fn a_notes_image_is_in_the_archive_beside_it_byte_for_byte() {
    let w = World::new();
    let picture: Vec<u8> = (0..150_000_u32).map(|n| (n % 247) as u8).collect();
    w.note_with_asset("Trip", "view.png", &picture);
    let (out, entries) = w.all();
    assert_eq!(out["missing"], 0);
    assert!(entries.iter().any(|(name, _)| name == "Notes/Trip.md"));
    assert_eq!(find(&entries, "Notes/Trip.assets/view.png"), picture);
}

#[test]
fn two_notes_with_one_title_keep_their_images_apart() {
    let w = World::new();
    w.note_with_asset("Same", "a.png", b"first picture");
    w.note_with_asset("Same", "a.png", b"second picture");
    let (_, entries) = w.all();
    assert_eq!(find(&entries, "Notes/Same.assets/a.png"), b"first picture");
    assert_eq!(
        find(&entries, "Notes/Same 2.assets/a.png"),
        b"second picture"
    );
}

#[test]
fn a_notes_image_whose_bytes_are_gone_is_named_not_dropped() {
    let w = World::new();
    let (_, hash) = w.note_with_asset("Trip", "view.png", b"lost picture");
    w.scratch
        .vault
        .blobs()
        .expect("a store")
        .remove(&hash)
        .expect("removed");
    let (out, entries) = w.all();
    assert_eq!(out["missing"], 1);
    assert_eq!(
        out["left_out"],
        json!([{ "name": "Notes/Trip.assets/view.png", "why": "not on this phone" }])
    );
    assert!(
        entries
            .iter()
            .all(|(name, _)| name != "Notes/Trip.assets/view.png")
    );
    assert!(has_bytes(
        find(&entries, "Left out.txt"),
        b"Notes/Trip.assets/view.png"
    ));
}

#[test]
fn lossless_export_all_preserves_money_ledger_photo_companions_people_events_and_tasks() {
    let w = World::new();

    // Money: category, budget, checkpoint, rule, split, and transfer.
    let acct1 = w.id(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let acct2 = w.id(
        "account.add",
        json!({ "title": "Savings", "type": "savings", "currency": "USD" }),
    );
    w.ok(
        "checkpoint.add",
        json!({ "account_id": &acct1, "day": "2026-03-01", "balance": "1000.00"}),
    );
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food.groceries", "amount": "500.00", "carry": true }),
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "market", "category_id": "category:food.groceries" }),
    );
    w.ok(
        "txn.add",
        json!({
            "account_id": &acct1,
            "posted_on": "2026-03-02",
            "amount": "25.00", "flow": "out",
            "title": "Green Market",
            "splits": [
                { "category_id": "category:food.groceries", "amount": "20.00", "flow": "out"},
                { "category_id": "category:food", "amount": "5.00", "flow": "out"}
            ]
        }),
    );
    let outflow = w.id(
        "txn.add",
        json!({
            "account_id": &acct1,
            "posted_on": "2026-03-03",
            "amount": "100.00", "flow": "out",
            "title": "Transfer out"
        }),
    );
    let inflow = w.id(
        "txn.add",
        json!({
            "account_id": &acct2,
            "posted_on": "2026-03-03",
            "amount": "100.00", "flow": "in",
            "title": "Transfer in"
        }),
    );
    w.ok(
        "txn.link_transfer",
        json!({ "id": &outflow, "other_id": &inflow }),
    );

    // Photos: Live Photo motion clip (`motion_blob`) + RAW+JPEG companion (`companion_blob`).
    let live_still = b"live-still-heic";
    let live_motion = b"live-motion-mov";
    let live_still_hash = w.stage(live_still);
    let live_motion_hash = w.stage(live_motion);
    w.ok(
        "photo.add",
        json!({
            "blob": live_still_hash,
            "media_type": "image/heic",
            "motion_blob": live_motion_hash,
            "motion_duration_s": 1.5,
            "taken_at": "2025-08-01T12:00:00.000Z",
            "offset_min": 0
        }),
    );
    let raw_bytes = b"raw-dng-bytes";
    let jpeg_companion = b"jpeg-companion-bytes";
    let raw_hash = w.stage(raw_bytes);
    let jpeg_hash = w.stage(jpeg_companion);
    w.ok(
        "photo.add",
        json!({
            "blob": raw_hash,
            "media_type": "image/x-adobe-dng",
            "companion_blob": jpeg_hash,
            "companion_media_type": "image/jpeg",
            "taken_at": "2025-08-02T12:00:00.000Z",
            "offset_min": 0
        }),
    );

    // People: department, notes, and extra org with department.
    let person_id = w.id(
        "person.add",
        json!({
            "title": "Nadia Lin",
            "org": "Helios",
            "department": "Optics",
            "role": "Lead",
            "notes": "Works on lenses"
        }),
    );
    w.ok(
        "person.add_org",
        json!({
            "id": &person_id,
            "org": "Photonics Guild",
            "department": "Standards",
            "role": "Chair"
        }),
    );

    // Events: conference_url + lat/lon on event and on an occurrence override.
    let series_id = w.id(
        "event.add",
        json!({
            "title": "Optics Sync",
            "starts": "2026-04-06T09:00",
            "ends": "2026-04-06T10:00",
            "zone": "UTC",
            "rule": "FREQ=WEEKLY",
            "conference_url": "https://meet.example.test/sync",
            "lat": 37.7749,
            "lon": -122.4194
        }),
    );
    w.ok(
        "event.edit_occurrence",
        json!({
            "id": &series_id,
            "original_start": "2026-04-13T09:00:00",
            "action": "override",
            "conference_url": "https://meet.example.test/override",
            "lat": 48.8566,
            "lon": 2.3522
        }),
    );

    // Tasks: location_name, lat, lon, radius_m, proximity.
    w.ok(
        "task.add",
        json!({
            "title": "Pick up film",
            "location_name": "Corner Lab",
            "location_lat": 51.5074,
            "location_lon": -0.1278,
            "location_radius_m": 150.0,
            "location_proximity": "enter"
        }),
    );

    let (out, entries) = w.all();
    assert_eq!(out["missing"], 0);

    // Verify Money/ledger.json completeness.
    let ledger: Value = serde_json::from_slice(find(&entries, "Money/ledger.json")).expect("json");
    assert_eq!(ledger["schema"], "centraid.money.v1");
    assert_eq!(ledger["accounts"].as_array().map(Vec::len), Some(2));
    assert_eq!(ledger["budgets"].as_array().map(Vec::len), Some(1));
    assert_eq!(ledger["checkpoints"].as_array().map(Vec::len), Some(1));
    assert_eq!(ledger["rules"].as_array().map(Vec::len), Some(1));
    assert_eq!(ledger["transfers"].as_array().map(Vec::len), Some(1));
    assert!(
        ledger["txns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["splits"].as_array().map(Vec::len) == Some(2))
    );

    // Verify Live Photo motion clip and RAW+JPEG companion in Photos/.
    assert_eq!(
        find(&entries, "Photos/2025/2025-08-01 120000.heic"),
        live_still
    );
    assert_eq!(
        find(&entries, "Photos/2025/2025-08-01 120000.mov"),
        live_motion
    );
    assert_eq!(
        find(&entries, "Photos/2025/2025-08-02 120000.dng"),
        raw_bytes
    );
    assert_eq!(
        find(&entries, "Photos/2025/2025-08-02 120000.jpg"),
        jpeg_companion
    );
    let (_, photo_zip_entries) = {
        let zip_out = w.ok("photo.export_zip", json!({}));
        let bytes = std::fs::read(zip_out["path"].as_str().unwrap()).unwrap();
        (zip_out, stored_entries(&bytes).unwrap())
    };
    assert_eq!(
        find(&photo_zip_entries, "2025/2025-08-01 120000.mov"),
        live_motion
    );
    assert_eq!(
        find(&photo_zip_entries, "2025/2025-08-02 120000.jpg"),
        jpeg_companion
    );

    // Verify People vCard and CSV preserve department, notes, and extra orgs.
    let vcf = String::from_utf8_lossy(find(&entries, "People/people.vcf")).replace("\r\n ", "");
    assert!(vcf.contains("ORG:Helios;Optics"), "{vcf}");
    assert!(vcf.contains("NOTE:Works on lenses"), "{vcf}");
    assert!(vcf.contains("ORG:Photonics Guild;Standards;Chair"), "{vcf}");
    let csv = String::from_utf8(w.content("person.export_csv", json!({}))).expect("utf-8");
    assert!(
        csv.contains("Department,Notes,Extra organizations"),
        "{csv}"
    );
    assert!(csv.contains("Optics"), "{csv}");
    assert!(csv.contains("Works on lenses"), "{csv}");
    assert!(csv.contains("Photonics Guild; Standards; Chair"), "{csv}");

    // Verify Calendar ICS preserves GEO and X-CENTRAID-CONFERENCE-URL on event + override.
    let cal = String::from_utf8_lossy(find(&entries, "Calendar/calendar.ics")).replace("\r\n ", "");
    assert!(cal.contains("GEO:37.7749;-122.4194"), "{cal}");
    assert!(
        cal.contains("X-CENTRAID-CONFERENCE-URL:https://meet.example.test/sync"),
        "{cal}"
    );
    assert!(cal.contains("GEO:48.8566;2.3522"), "{cal}");
    assert!(
        cal.contains("X-CENTRAID-CONFERENCE-URL:https://meet.example.test/override"),
        "{cal}"
    );

    // Verify Reminders ICS preserves structured location and X-CENTRAID-LOCATION-*.
    let rem =
        String::from_utf8_lossy(find(&entries, "Reminders/reminders.ics")).replace("\r\n ", "");
    assert!(rem.contains("X-CENTRAID-LOCATION-NAME:Corner Lab"), "{rem}");
    assert!(rem.contains("X-CENTRAID-LOCATION-LAT:51.5074"), "{rem}");
    assert!(rem.contains("X-CENTRAID-LOCATION-LON:-0.1278"), "{rem}");
    assert!(rem.contains("X-CENTRAID-LOCATION-RADIUS-M:150"), "{rem}");
    assert!(rem.contains("X-CENTRAID-LOCATION-PROXIMITY:enter"), "{rem}");
    assert!(
        rem.contains(
            "X-APPLE-STRUCTURED-LOCATION;VALUE=URI;X-APPLE-RADIUS=150;X-TITLE=\"Corner Lab\":geo:51.5074,-0.1278"
        ),
        "{rem}"
    );
}

#[test]
fn a_note_whose_file_name_was_taken_keeps_its_title_on_reimport() {
    use centraid_vault::commands::note_portable::{SourceFile, parse};
    let w = World::new();
    w.id("note.add", json!({"title":"Today","body":"first"}));
    w.id("note.add", json!({"title":"Today","body":"second"}));
    let (_, entries) = w.all();
    let second = parse(&SourceFile {
        path: "Today 2.md".to_owned(),
        text: String::from_utf8(find(&entries, "Notes/Today 2.md").to_vec()).expect("text"),
        blob: None,
        media_type: None,
    })
    .expect("parsed");
    assert_eq!(second.title, "Today");
    assert_eq!(second.body, "second");
}

#[test]
fn damaged_originals_are_left_out_of_every_archive() {
    let w = World::new();
    let original = vec![b'x'; 170_000];
    let (_, hash) = w.note_with_asset("Boat", "picture.png", &original);
    w.ok(
        "document.add",
        json!({"title":"Copy.png","blob":hash,"media_type":"image/png"}),
    );
    w.ok("photo.add", json!({"blob":hash,"media_type":"image/png","taken_at":"2026-06-01T12:00:00.000Z","offset_min":0}));
    let path = w
        .scratch
        .vault
        .blobs()
        .expect("store")
        .path_of(&hash)
        .expect("ok")
        .expect("path");
    std::fs::write(path, vec![b'y'; original.len()]).expect("damaged file");
    for (command, expected) in [
        ("vault.export_all", 3),
        ("document.export_zip", 1),
        ("photo.export_zip", 1),
    ] {
        let out = w.ok(command, json!({}));
        assert_eq!(out["missing"], expected, "{command}");
        let bytes = std::fs::read(out["path"].as_str().expect("path")).expect("zip");
        let entries = stored_entries(&bytes).expect("valid zip");
        assert!(has_bytes(find(&entries, "Left out.txt"), b".png"));
        assert!(!has_bytes(&bytes, &[b'y'; 128]));
    }
}

#[test]
fn a_manual_connection_survives_export_but_never_exports_locker_or_trash() {
    let w = World::new();
    let note = w.id("note.add", json!({"title":"Map","body":"Local"}));
    let other = w.id("note.add", json!({"title":"Map","body":"Elsewhere"}));
    let person = w.id("person.add", json!({"title":"Maya"}));
    let gone = w.id("person.add", json!({"title":"Former"}));
    let locked = locker::item_id(w.world());
    locker::add(
        w.world(),
        &locked,
        "login",
        "Private",
        vec![locker::plain("username", "Secret")],
    );
    w.ok("link.add", json!({"a":&other,"b":&person}));
    w.ok("link.add", json!({"a":&note,"b":&gone}));
    w.ok("link.add", json!({"a":&locked,"b":&person}));
    w.ok("entity.trash", json!({"id":&gone}));
    let (_, entries) = w.all();
    let connections = find(&entries, "Connections.json");
    let map: Value = serde_json::from_slice(connections).expect("valid links");
    let links = map["links"].as_array().expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["relation"], "linked");
    let mut ends = [
        links[0]["from"].as_str().expect("from"),
        links[0]["to"].as_str().expect("to"),
    ];
    ends.sort_unstable();
    let mut expected = [other.as_str(), person.as_str()];
    expected.sort_unstable();
    assert_eq!(ends, expected);
    assert_eq!(map["items"][&other]["file"], "Notes/Map 2.md");
    assert_eq!(map["items"][&person]["title"], "Maya");
    assert_eq!(map["items"].as_object().expect("items").len(), 2);
    assert!(!has_bytes(connections, gone.as_bytes()));
    assert!(!has_bytes(connections, locked.as_bytes()));
    assert!(!has_bytes(connections, b"Private"));
}

#[test]
fn equivalent_names_keep_both_documents_note_attachments_and_links() {
    use centraid_vault::commands::note_portable::{SourceFile, parse};

    let w = World::new();
    let (first, _) = w.note_with_asset("Café", "photo.png", b"first picture");
    let (second, _) = w.note_with_asset("Cafe\u{301}", "Café.png", b"second picture");
    let another = w.stage(b"third picture");
    w.ok(
        "note.asset_add",
        json!({"id":second, "blob":another, "name":"Cafe\u{301}.png", "media_type":"image/png"}),
    );
    w.ok("link.add", json!({"a":first,"b":second}));
    for (name, data) in [("Café.txt", "original"), ("Cafe\u{301}.TXT", "decomposed")] {
        let blob = w.stage(data.as_bytes());
        w.ok(
            "document.add",
            json!({"title":name, "blob":blob, "media_type":"text/plain"}),
        );
    }

    let (_, all) = w.all();
    let links: Value = serde_json::from_slice(find(&all, "Connections.json")).expect("links");
    assert_eq!(links["items"][&first]["file"], "Notes/Café.md");
    assert_eq!(links["items"][&second]["file"], "Notes/Cafe\u{301} 2.md");
    let standalone = stored_entries(&w.content("note.export", json!({}))).expect("notes");
    for (entries, prefix) in [(&all, "Notes/"), (&standalone, "")] {
        let path = format!("{prefix}Cafe\u{301} 2.md");
        let note = parse(&SourceFile {
            text: String::from_utf8(find(entries, &path).to_vec()).expect("Markdown"),
            path,
            blob: None,
            media_type: None,
        })
        .expect("read back second note");
        assert_eq!(note.title, "Cafe\u{301}");
        assert_eq!(
            find(entries, &format!("{prefix}Café.assets/photo.png")),
            b"first picture"
        );
        assert_eq!(
            find(entries, &format!("{prefix}Cafe\u{301} 2.assets/Café.png")),
            b"second picture"
        );
        assert_eq!(
            find(
                entries,
                &format!("{prefix}Cafe\u{301} 2.assets/2 Cafe\u{301}.png")
            ),
            b"third picture"
        );
    }
    let docs = w.ok("document.export_zip", json!({}));
    let standalone =
        stored_entries(&std::fs::read(docs["path"].as_str().expect("path")).expect("read zip"))
            .expect("Docs");
    for (entries, prefix) in [(&all, "Docs/"), (&standalone, "")] {
        assert_eq!(find(entries, &format!("{prefix}Café.txt")), b"original");
        assert_eq!(
            find(entries, &format!("{prefix}Cafe\u{301} 2.TXT")),
            b"decomposed"
        );
    }
}

#[test]
fn notebook_paths_cannot_replace_a_markdown_file_or_its_attachment_directory() {
    for root_first in [true, false] {
        let w = World::new();
        let notebook = w.id(
            "container.add",
            json!({"kind":"notebook","title":"Roadmap.md"}),
        );
        let nested = || {
            w.id(
                "note.add",
                json!({"title":"Week","body":"Weekend","parent_id":notebook}),
            )
        };
        let root = || {
            w.id(
                "note.add",
                json!({"title":"Roadmap","body":"Whole project"}),
            )
        };
        let (first, second) = if root_first {
            (root(), nested())
        } else {
            let second = nested();
            (root(), second)
        };
        w.ok("link.add", json!({"a":first,"b":second}));
        w.id(
            "note.add",
            json!({"title":"Friday","body":"Review","parent_id":notebook}),
        );
        let assets = w.id(
            "container.add",
            json!({"kind":"notebook","title":"Trip.assets"}),
        );
        w.id(
            "note.add",
            json!({"title":"Day","body":"Walk","parent_id":assets}),
        );
        w.note_with_asset("Trip", "view.png", b"the image");
        let (file, folder) = if root_first {
            ("Roadmap.md", "Roadmap.md folder")
        } else {
            ("Roadmap 2.md", "Roadmap.md")
        };
        let (_, all) = w.all();
        let links: Value = serde_json::from_slice(find(&all, "Connections.json")).expect("links");
        assert_eq!(links["items"][&first]["file"], format!("Notes/{file}"));
        assert_eq!(
            links["items"][&second]["file"],
            format!("Notes/{folder}/Week.md")
        );
        let alone = stored_entries(&w.content("note.export", json!({}))).expect("notes");
        for (entries, prefix) in [(&all, "Notes/"), (&alone, "")] {
            assert!(has_bytes(
                find(entries, &format!("{prefix}{file}")),
                b"Whole project"
            ));
            assert!(has_bytes(
                find(entries, &format!("{prefix}{folder}/Week.md")),
                b"Weekend"
            ));
            assert!(has_bytes(
                find(entries, &format!("{prefix}{folder}/Friday.md")),
                b"Review"
            ));
            assert!(has_bytes(
                find(entries, &format!("{prefix}Trip.assets/Day.md")),
                b"Walk"
            ));
            assert!(has_bytes(
                find(entries, &format!("{prefix}Trip 2.md")),
                b"see the picture"
            ));
            assert_eq!(
                find(entries, &format!("{prefix}Trip 2.assets/view.png")),
                b"the image"
            );
        }
    }
}

#[test]
fn document_directories_and_missing_files_report_have_separate_paths() {
    let w = World::new();
    let folder = |title: &str| w.id("container.add", json!({"kind":"folder","title":title}));
    let first = folder("Café");
    let second = folder("CAFE\u{301}");
    let doc = |title: &str, folder: Option<&str>, data: &[u8]| {
        let blob = w.stage(data);
        w.id(
            "document.add",
            json!({"title":title,"parent_id":folder,"blob":blob,"media_type":"text/plain"}),
        );
        blob
    };
    doc("Caption.txt", Some(&first), b"first");
    doc("Other.txt", Some(&second), b"second");
    doc("More.txt", Some(&second), b"same folder");
    doc("Left out.txt", None, b"user content");
    let missing = doc("Lost.txt", None, b"gone");
    w.scratch
        .vault
        .blobs()
        .expect("store")
        .remove(&missing)
        .expect("remove");
    let docs = w.ok("document.export_zip", json!({}));
    let entries =
        stored_entries(&std::fs::read(docs["path"].as_str().expect("path")).expect("read zip"))
            .expect("Docs");
    assert_eq!(find(&entries, "Café/Caption.txt"), b"first");
    assert_eq!(find(&entries, "CAFE\u{301} folder/Other.txt"), b"second");
    assert_eq!(
        find(&entries, "CAFE\u{301} folder/More.txt"),
        b"same folder"
    );
    assert_eq!(find(&entries, "Left out 2.txt"), b"user content");
    assert!(has_bytes(find(&entries, "Left out.txt"), b"Lost.txt"));
}

#[test]
fn files_held_by_each_allowed_owner_are_in_the_full_archive_only() {
    let (w, pdf, _) = seeded();
    let kinds = w.strings(
        "SELECT home_kind FROM home_shape WHERE kind = 'document' AND home_kind <> 'folder'",
        &[],
    );
    assert_eq!(kinds.len(), 6);
    for kind in &kinds {
        let owner: String = w.one(
            "SELECT id FROM entity WHERE kind = ?1 AND deleted_at IS NULL ORDER BY n DESC LIMIT 1",
            &[kind],
        );
        let blob = w.stage(format!("held by {kind}").as_bytes());
        w.id(
            "document.add",
            json!({"title":"Cycle.m4a","blob":blob,"media_type":"audio/mp4","parent_id":owner}),
        );
    }
    let writes = w.writes();
    let (out, entries) = w.all();
    assert_eq!(out["missing"], 1);
    assert_eq!(find(&entries, "Docs/Taxes/Receipt.pdf"), pdf);
    assert_eq!(
        find(&entries, "Docs/Attachments/Person - Maya Rao/Cycle.m4a"),
        b"held by person"
    );
    let standalone = w.ok("document.export_zip", json!({}));
    let bytes = std::fs::read(standalone["path"].as_str().expect("path")).expect("Docs ZIP");
    assert_eq!(standalone["count"], 1);
    for kind in &kinds {
        let payload = format!("held by {kind}");
        let copies = entries
            .iter()
            .filter(|(path, contents)| {
                path.starts_with("Docs/Attachments/")
                    && path.ends_with("/Cycle.m4a")
                    && contents == payload.as_bytes()
            })
            .count();
        assert_eq!(copies, 1, "{kind}");
        assert!(!has_bytes(&bytes, payload.as_bytes()));
    }
    assert_eq!(w.writes(), writes);
}

#[test]
fn duplicate_owner_titles_keep_separate_originals_and_only_live_owners_are_exported() {
    let w = World::new();
    let owner = |title: &str| w.id("person.add", json!({"title":title}));
    let capture = |home: &str, contents: &[u8]| {
        let blob = w.stage(contents);
        w.id(
            "document.add",
            json!({"title":"Cycle.m4a","blob":blob,"media_type":"audio/mp4","parent_id":home}),
        );
        blob
    };
    let first = owner("Aurora/Blue");
    let second = owner("Aurora:Blue");
    let gone = owner("Private owner");
    capture(&first, b"first");
    capture(&second, b"second");
    capture(&gone, b"private original");
    let missing = capture(&first, b"gone");
    w.ok("entity.trash", json!({"id":gone}));
    w.scratch
        .vault
        .blobs()
        .expect("store")
        .remove(&missing)
        .expect("remove");
    let (out, entries) = w.all();
    assert_eq!(
        find(&entries, "Docs/Attachments/Person - Aurora-Blue/Cycle.m4a"),
        b"first"
    );
    assert_eq!(
        find(
            &entries,
            "Docs/Attachments/Person - Aurora-Blue folder/Cycle.m4a"
        ),
        b"second"
    );
    assert_eq!(
        out["left_out"],
        json!([{"name":"Docs/Attachments/Person - Aurora-Blue/Cycle 2.m4a","why":"not on this phone"}])
    );
    let zip = std::fs::read(out["path"].as_str().expect("path")).expect("full ZIP");
    assert!(!has_bytes(&zip, b"Private owner"));
    assert!(!has_bytes(&zip, b"private original"));
}

#[test]
fn widget_recipes_have_history_and_export_only_the_live_choices() {
    let w = World::new();
    let recipe = json!({"size":"small","layout":"single","look":"own","parts":[{"source":"water","button":true}]});
    let id = w.id("widget.add", json!({"title":"My water","recipe":recipe}));
    let version = || w.one::<i64>("SELECT edit_version FROM entity WHERE id=?1", &[&id]);
    let saved = version();
    let mut changed = recipe.clone();
    changed["look"] = json!("quiet");
    w.ok(
        "widget.edit",
        json!({"id":id,"expected_rev":saved,"title":"Renamed","recipe":changed}),
    );
    w.refused(
        "widget.edit",
        json!({"id":id,"expected_rev":saved,"title":"Stale","recipe":recipe}),
    );
    let archive =
        || serde_json::from_slice::<Value>(find(&w.all().1, "Widgets.jsonl")).expect("a recipe");
    assert_eq!(archive()["recipe"]["look"], "quiet");
    w.ok("history.undo", json!({"id":id,"seq":version()}));
    let exported = archive();
    assert_eq!(exported["title"], "My water");
    assert_eq!(exported["recipe"]["look"], "own");
    assert_eq!(exported["recipe"]["parts"][0]["button"], true);
    assert!(exported.get("placement").is_none());
    w.ok("entity.trash", json!({"id":id}));
    assert!(w.all().1.iter().all(|(name, _)| name != "Widgets.jsonl"));
    w.ok("entity.restore", json!({"id":id}));
    assert_eq!(archive(), exported);
}

#[test]
fn widget_recipes_refuse_fake_sources_code_dead_items_and_undrawable_parts() {
    let w = World::new();
    let note = w.note("An ordinary note");
    let attempt = |size: &str, look: &str, part: Value| json!({"title":"Example","recipe":{"layout":"single","size":size,"look":look,"parts":[part]}});
    for (size, look, part) in [
        ("small", "own", json!({"source":"locker_item"})),
        ("small", "own", json!({"source":"cycle_day"})),
        ("small", "own", json!({"source":"payments"})),
        ("large", "own", json!({"source":"note","item_id":note})),
        ("medium", "own", json!({"source":"water"})),
        ("small", "photo", json!({"source":"note","item_id":note})),
        ("small", "#ff0000", json!({"source":"note","item_id":note})),
        ("small", "own", json!({"source":"goal","item_id":note})),
        ("small", "own", json!({"source":"event","item_id":note})),
        (
            "small",
            "own",
            json!({"source":"note","item_id":note,"button":true}),
        ),
        (
            "small",
            "own",
            json!({"source":"note","item_id":note,"off":true}),
        ),
        (
            "small",
            "own",
            json!({"source":"note","item_id":note,"script":"anything"}),
        ),
        (
            "small",
            "own",
            json!({"source":"note","item_id":note,"countdown":{"dots":true,"date":true}}),
        ),
    ] {
        w.refused("widget.add", attempt(size, look, part));
    }
    assert_eq!(w.one::<i64>("SELECT count(*) FROM widget", &[]), 0);
    let valid = attempt("medium", "blue", json!({"source":"note","item_id":note}));
    w.ok("widget.add", valid.clone());
    w.ok("entity.trash", json!({"id":note}));
    w.refused("widget.add", valid);
}
