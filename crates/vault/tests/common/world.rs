//! A founded, command-accessible vault with valid graph fixtures.

use centraid_vault::commands::Registry;
use centraid_vault::model::Kind;
use centraid_vault::{Command, CommandOutcome, CommandStatus, CommitTx, Principal, Vault};

pub const AT: &str = "2026-03-01T09:00:00.000Z";

pub struct World {
    pub scratch: super::Scratch,
    pub registry: Registry,
}

impl World {
    pub fn new(seed: &str) -> Self {
        Self {
            scratch: super::Scratch::founded(seed).expect("a vault"),
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    pub fn vault(&self) -> &Vault {
        &self.scratch.vault
    }

    /// Run a command; the clock moves a second first, so a stamp changes exactly when a command
    /// touched the entity.
    pub fn run(&self, name: &str, input: serde_json::Value) -> CommandOutcome {
        self.scratch.clock.advance_ms(1_000);
        self.vault()
            .execute(
                &self.registry,
                &Principal::owner("phone"),
                &Command::new(name, input),
            )
            .unwrap_or_else(|error| panic!("`{name}`: {error}"))
    }

    pub fn ok(&self, name: &str, input: serde_json::Value) -> serde_json::Value {
        let outcome = self.run(name, input);
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            outcome.detail
        );
        outcome.output
    }

    pub fn refused(&self, name: &str, input: serde_json::Value) -> String {
        let outcome = self.run(name, input);
        assert_eq!(
            outcome.status,
            CommandStatus::Failed,
            "{name} was not refused"
        );
        crate::common::said(&outcome).expect("a sentence")
    }

    pub fn commit(&self, body: impl FnOnce(&CommitTx<'_>) -> centraid_vault::Result<()>) {
        self.vault()
            .commit(|tx| body(tx))
            .expect("the commit lands");
    }

    pub fn one<T: rusqlite::types::FromSql>(&self, sql: &str, params: &[&str]) -> T {
        let bound: Vec<rusqlite::types::Value> =
            params.iter().map(|p| super::bind_param(p)).collect();
        self.vault()
            .read(|connection| {
                Ok(connection.query_row(
                    sql,
                    rusqlite::params_from_iter(bound),
                    super::first_column,
                )?)
            })
            .unwrap_or_else(|error| panic!("{sql}: {error}"))
    }

    pub fn strings(&self, sql: &str, params: &[&str]) -> Vec<String> {
        let bound: Vec<rusqlite::types::Value> =
            params.iter().map(|p| super::bind_param(p)).collect();
        self.vault()
            .read(|connection| {
                let mut statement = connection.prepare(sql)?;
                Ok(statement
                    .query_map(rusqlite::params_from_iter(bound), |row| {
                        match row.get_ref(0)? {
                            rusqlite::types::ValueRef::Text(bytes) => {
                                Ok(String::from_utf8_lossy(bytes).into_owned())
                            }
                            rusqlite::types::ValueRef::Blob(bytes) if bytes.len() == 16 => {
                                Ok(centraid_vault::id::format_id_bytes(bytes)
                                    .unwrap_or_else(|_| hex::encode(bytes)))
                            }
                            rusqlite::types::ValueRef::Blob(bytes) => Ok(hex::encode(bytes)),
                            rusqlite::types::ValueRef::Integer(n) => Ok(n.to_string()),
                            rusqlite::types::ValueRef::Real(f) => Ok(f.to_string()),
                            rusqlite::types::ValueRef::Null => Ok(String::new()),
                        }
                    })?
                    .collect::<rusqlite::Result<Vec<String>>>()?)
            })
            .unwrap_or_else(|error| panic!("{sql}: {error}"))
    }

    pub fn stamp(&self, id: &str) -> String {
        let ms: i64 = self.one("SELECT updated_at FROM entity WHERE id = ?1", &[id]);
        centraid_vault::clock::format_iso_ms(ms)
    }

    pub fn mint(&self) -> String {
        self.vault().ids().next()
    }

    /// A minimal entity of this kind in its requested home.
    pub fn bare(&self, kind: Kind, title: &str, parent: Option<&str>) -> String {
        let id = self.mint();
        let account =
            (kind == Kind::Transaction).then(|| self.bare(Kind::Account, "Fixture account", None));
        self.commit(|tx| {
            tx.insert_entity_in(&id, kind, title, parent, AT)?;
            host_row(tx.connection(), &id, kind, account.as_deref())
        });
        id
    }

    /// An entity of `kind` named `title`, in the first home its kind may sit in when its kind needs
    /// one (the home is made first, the same way): the lookups say what a kind needs, not this file.
    pub fn made(&self, kind: Kind, title: &str) -> String {
        let (needs_home, named): (bool, bool) = self
            .vault()
            .read(|c| {
                Ok(c.query_row(
                    "SELECT may_be_top = 0, may_be_named FROM entity_kind WHERE code = ?1",
                    [kind.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .expect("a kind row");
        let home = needs_home.then(|| {
            let holder: String = self.one(
                "SELECT home_kind FROM home_shape WHERE kind = ?1 ORDER BY home_kind LIMIT 1",
                &[kind.as_str()],
            );
            self.made(Kind::parse(&holder).expect("a kind"), "Holder")
        });
        self.bare(kind, if named { title } else { "" }, home.as_deref())
    }

    pub fn person(&self, name: &str) -> String {
        let id = self.mint();
        self.commit(|tx| super::add_person(tx, &id, name, AT));
        id
    }

    pub fn note(&self, title: &str) -> String {
        let id = self.mint();
        let id_bytes = centraid_vault::id::parse_id_bytes(&id).expect("valid id");
        self.commit(|tx| {
            tx.insert_entity_in(&id, Kind::Note, title, None, AT)?;
            tx.connection().execute(
                "INSERT INTO note (id, body) VALUES (?1, '')",
                [id_bytes.as_slice()],
            )?;
            Ok(())
        });
        id
    }

    pub fn container(&self, kind: &str, title: &str) -> String {
        self.ok(
            "container.add",
            serde_json::json!({"kind": kind, "title": title}),
        )["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    }

    /// The kinds whose lookup row says `linkable = want`.
    pub fn kinds_linkable(&self, want: bool) -> Vec<Kind> {
        self.strings(
            "SELECT code FROM entity_kind WHERE linkable = ?1 ORDER BY code",
            &[if want { "1" } else { "0" }],
        )
        .iter()
        .map(|code| Kind::parse(code).expect("a kind the model knows"))
        .collect()
    }
}

/// The smallest kind row the schema accepts for `kind`, written beside its entity row: the commit
/// guard holds every entity to its host table. A transaction line names `account`, an account the
/// caller made first.
///
/// # Errors
/// What SQLite refused.
pub fn host_row(
    db: &rusqlite::Connection,
    id: &str,
    kind: Kind,
    account: Option<&str>,
) -> centraid_vault::Result<()> {
    let key = centraid_vault::id::parse_id_bytes(id)?;
    match kind {
        Kind::Document | Kind::Photo => {
            db.execute(
                "INSERT OR IGNORE INTO blob(hash,size) VALUES (zeroblob(32),0)",
                [],
            )?;
            if kind == Kind::Photo {
                db.execute("INSERT INTO photo(id,blob,media_type,form,effective_at) VALUES (?,zeroblob(32),'image/jpeg','photo',0)", [key])?;
            } else {
                db.execute(
                    "INSERT INTO document(id,blob,media_type) VALUES (?,zeroblob(32),'text/plain')",
                    [key],
                )?;
            }
        }
        Kind::Transaction => {
            let account = account.expect("a transaction line names its account");
            db.execute("INSERT INTO txn(id,account_id,posted_on,amount_minor,entered) VALUES (?,?, '2026-03-01',-1,'hand')", rusqlite::params![key, centraid_vault::id::parse_id_bytes(account)?])?;
        }
        Kind::Account => {
            db.execute(
                "INSERT INTO account(id,type,currency) VALUES (?,'checking','USD')",
                [key],
            )?;
        }
        Kind::Goal => {
            db.execute(
                "INSERT INTO goal(id,target_minor,starting_minor) VALUES (?1,1000,0)",
                [key],
            )?;
        }
        Kind::Widget => {
            let recipe = serde_json::json!({"size":"small","layout":"single","look":"own","parts":[{"source":"water"}]});
            db.execute(
                "INSERT INTO widget(id,recipe) VALUES (?1,?2)",
                rusqlite::params![key, recipe.to_string()],
            )?;
        }
        Kind::Medicine => {
            db.execute("INSERT INTO medicine(id) VALUES (?1)", [key])?;
        }
        Kind::CycleDay => {
            db.execute("INSERT INTO cycle_day(id,day,bleeding,feelings) SELECT ?1,date('2026-01-01','+'||count(*)||' days'),'light','[]' FROM cycle_day", [key])?;
        }
        Kind::FoodEntry => {
            db.execute(
                "INSERT INTO food_entry(id,day,meal) VALUES (?1,'2026-06-15','snacks')",
                [key],
            )?;
        }
        Kind::Reading => {
            db.execute("INSERT INTO reading(id,person_id,metric,at,value) SELECT ?, self_id,'weight_kg',1,1 FROM vault", [key])?;
        }
        Kind::Workout | Kind::Touch => {
            db.execute("INSERT INTO activity (id, kind, is_exercise, type_id, starts) SELECT ?1, ?2, ?2 = 'workout', id, 1 FROM grouping WHERE kind = ?2 || '_kind' ORDER BY id LIMIT 1", rusqlite::params![key, kind.as_str()])?;
        }
        Kind::Event => {
            db.execute(
                "INSERT INTO event(id,starts,timing) VALUES (?,'2026-03-01','all-day')",
                [key],
            )?;
        }
        Kind::LockerItem => {
            db.execute(
                "INSERT INTO locker_item(id,type) VALUES (?,'passport')",
                [key],
            )?;
        }
        _ if kind.is_container() => {
            db.execute(
                "INSERT INTO grouping(id,kind) VALUES (?,?)",
                rusqlite::params![key, kind.as_str()],
            )?;
        }
        _ if kind.is_concept() => {
            db.execute(
                "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, ?, ?, ?)",
                rusqlite::params![key, kind.as_str(), id],
            )?;
        }
        _ => {
            db.execute(
                &format!("INSERT INTO {}(id) VALUES (?)", kind.host()),
                [key],
            )?;
        }
    }
    Ok(())
}
