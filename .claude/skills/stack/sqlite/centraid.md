# SQLite constraints

Start with the [baseline](../../../../contracts/migrations/001_baseline.sql) and the closest existing table. Follow [vault policy](../../change/vault-model.md) for schema changes. Keep binary identity, signed epoch milliseconds for audit instants and civil dates where the member supplied only a day. Use the injected clock. Represent filterable facts as columns.

- Keep writes short and atomic. Update in place to preserve identity and dependents. Protect invariants at the database boundary and return a clear refusal from commands. Test that an invalid direct write also fails.
- Give every index a reader or an integrity purpose. Bound reads with an indexed keyset and a unique tie-breaker. Verify the plan and walk the entire result, including missing values and equal keys.
- Protect incremental backup. Avoid page renumbering and vacuuming the live vault. Preserve secure deletion and bounded cleanup. Opening a database can write sidecars, so work on disposable copies of fixtures. Copying a live database file alone can lose committed work in the write-ahead log. Use the [vault’s snapshot path](../../../../crates/vault/src/backup/). Keep one writer and close every handle before replacing a file.

Use the [opener](../../../../crates/vault/src/file.rs) for exact durability settings. [General SQLite examples](general/) do not set Centraid policy.
