use crate::backup_support::{Rig, T0};
use crate::common;
use centraid_vault::backup::{drill, restore::Restore, store::MemoryStore};
use centraid_vault::commands::Registry;
use centraid_vault::portable::zip::stored_entries;
use centraid_vault::{Command, CommandStatus, Principal, Vault};
use serde_json::{Value, json};

fn execute(vault: &Vault, registry: &Registry, name: &str, input: Value) -> Value {
    let outcome = vault
        .execute(
            registry,
            &Principal::owner("phone"),
            &Command::new(name, input),
        )
        .expect("command");
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

fn export(vault: &Vault, registry: &Registry) -> Vec<Value> {
    let output = execute(vault, registry, "vault.export_all", json!({}));
    let bytes = std::fs::read(output["path"].as_str().expect("path")).expect("archive");
    let entries = stored_entries(&bytes).expect("zip");
    let Some((_, journal)) = entries
        .iter()
        .find(|(name, _)| name == "Health/Entries.jsonl")
    else {
        return Vec::new();
    };
    std::str::from_utf8(journal)
        .expect("text")
        .lines()
        .map(|line| serde_json::from_str(line).expect("entry"))
        .collect()
}

fn check_snapshot(rig: &Rig, store: &MemoryStore, when: u64) {
    let taken = rig.snapshot(when);
    let directory = tempfile::tempdir().expect("fresh phone");
    let path = directory.path().join("restored.db");
    let restore = Restore::open(&rig.keys, &[store], &taken.root.name).expect("open snapshot");
    restore.records(&path).expect("restore");
    let fresh = Vault::open(&path).expect("open restored vault");
    assert_eq!(
        drill::dump(&fresh).expect("recovered"),
        drill::dump(rig.vault()).expect("source")
    );
}

#[test]
fn health_entries_survive_export_import_backup_and_purge() {
    let rig = Rig::new("health-journal-source");
    let vault = rig.vault();
    let registry = Registry::with_system_commands().expect("registry");
    let write = |name: &str, input: Value| execute(vault, &registry, name, input);
    let gym = vault.ids().next();
    write(
        "workout.add",
        json!({"id":gym,"starts":"2026-02-03T06:00:00Z","offset_min":60,
        "exercises":[{"name":"Press","muscle":"Arms","rest_s":50,"sets":[{"done":true,"reps":8,"kg":45.5},{"done":false}]}]}),
    );
    let medicine = vault.ids().next();
    let initial = write(
        "medicine.add",
        json!({"id":medicine,"title":"A tablet","low_at":5,
        "plan":{"starts_on":"2026-01-01","dose":"1 tablet","note":"After lunch","rule":"FREQ=DAILY","times":["14:00"],"supply":10}}),
    );
    let change = write(
        "medicine.record",
        json!({"id":medicine,"expected_rev":initial["rev"],
        "dose":{"day":"2026-01-01","slot":"14:00","status":"taken","at":"2026-01-01T14:07:59.123Z"}}),
    );
    write(
        "medicine.edit",
        json!({"id":medicine,"expected_rev":change["rev"],"zone":"UTC",
        "plan":{"starts_on":"2026-05-01","dose":"A second plan","rule":"FREQ=WEEKLY;BYDAY=MO","times":["10:30"]}}),
    );
    let cycle = vault.ids().next();
    write(
        "cycle_day.add",
        json!({"id":cycle,"day":"2026-02-01","bleeding":"medium","feelings":["low"],"note":"Wait\nuntil Monday"}),
    );
    let food = vault.ids().next();
    write(
        "food_entry.add",
        json!({"id":food,"day":"2026-02-03","meal":"snacks","title":"Tea","amount":"one mug","kcal":0}),
    );
    let water = vault.ids().next();
    write(
        "reading.log",
        json!({"id":water,"at":"2026-02-03T15:00:00Z","offset_min":330,"size":"bottle","ml":750}),
    );
    let store = MemoryStore::new("health-journal");
    rig.pair(&store);
    check_snapshot(&rig, &store, T0);
    let journal = export(vault, &registry);
    assert_eq!(journal.len(), 5);
    assert_eq!(journal[1]["input"]["plans"].as_array().unwrap().len(), 2);
    assert_eq!(
        journal[1]["input"]["doses"][0]["at"],
        "2026-01-01T14:07:59.123Z"
    );
    assert_eq!(journal[3]["input"]["kcal"], 0.);
    assert!(journal[3]["input"].get("protein_g").is_none());
    let other = common::locker::world("health-journal-destination");
    for record in &journal {
        other.ok("health.import", record.clone());
    }
    assert_eq!(export(other.vault(), &other.registry), journal);
    let ids = [gym, medicine, cycle, food, water];
    write("entity.trash", json!({"ids":ids}));
    assert!(export(vault, &registry).is_empty());
    write("entity.restore", json!({"ids":ids}));
    assert_eq!(export(vault, &registry), journal);
    write("entity.trash", json!({"ids":ids}));
    for id in ids {
        write("entity.purge", json!({"id":id}));
    }
    let remaining: i64 = vault
        .read(|db| {
            Ok(db.query_row(
        "SELECT (SELECT count(*) FROM workout_exercise) + (SELECT count(*) FROM medicine_plan)
          + (SELECT count(*) FROM medicine_dose) + (SELECT count(*) FROM medicine)
          + (SELECT count(*) FROM cycle_day) + (SELECT count(*) FROM food_entry)
          + (SELECT count(*) FROM reading WHERE metric='water_ml')",[],|row|row.get(0))?)
        })
        .unwrap();
    assert_eq!(remaining, 0);
    check_snapshot(&rig, &store, T0 + 100);
}
