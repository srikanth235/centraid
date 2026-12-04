use crate::error::Result;
use rusqlite::{Connection, params};

#[derive(Clone, Copy)]
pub(super) enum Table {
    Live = 0,
    Past = 1,
    Gram = 2,
}
impl Table {
    fn names(self) -> (&'static str, &'static str, usize) {
        match self {
            Self::Live => ("search", "scope,title,facets,body,context", 5),
            Self::Past => ("search_past", "scope,title,facets,body,context", 5),
            Self::Gram => ("search_gram", "text,kind", 2),
        }
    }
}

pub(super) fn install(connection: &Connection) -> Result<()> {
    connection.execute_batch("PRAGMA temp.secure_delete=ON; CREATE TEMP TABLE IF NOT EXISTS centraid_index_batch(one INTEGER PRIMARY KEY);
        CREATE TEMP TABLE IF NOT EXISTS centraid_index_fts_insert(tab INTEGER NOT NULL,rowid INTEGER NOT NULL,c0 TEXT NOT NULL DEFAULT '',c1 TEXT NOT NULL DEFAULT '',c2 TEXT NOT NULL DEFAULT '',c3 TEXT NOT NULL DEFAULT '',c4 TEXT NOT NULL DEFAULT '',PRIMARY KEY(tab,rowid)) WITHOUT ROWID;
        CREATE TEMP TABLE IF NOT EXISTS centraid_index_fts_delete(tab INTEGER NOT NULL,rowid INTEGER NOT NULL,c0 TEXT NOT NULL DEFAULT '',c1 TEXT NOT NULL DEFAULT '',c2 TEXT NOT NULL DEFAULT '',c3 TEXT NOT NULL DEFAULT '',c4 TEXT NOT NULL DEFAULT '',PRIMARY KEY(tab,rowid)) WITHOUT ROWID;")?;
    Ok(())
}
pub(super) fn active(connection: &Connection) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM temp.centraid_index_batch)",
        [],
        |r| r.get(0),
    )?)
}
pub(super) fn begin(connection: &Connection) -> Result<()> {
    connection.execute("INSERT INTO temp.centraid_index_batch VALUES(1)", [])?;
    Ok(())
}
pub(super) fn finish(connection: &Connection) -> Result<()> {
    // FTS flushes its hash on descending rowids; ordered batches avoid one segment per part (#1244).
    for table in [Table::Live, Table::Past, Table::Gram] {
        let (name, columns, count) = table.names();
        let values = (0..count)
            .map(|n| format!("c{n}"))
            .collect::<Vec<_>>()
            .join(",");
        connection.execute(&format!("INSERT INTO {name}({name},rowid,{columns}) SELECT 'delete',rowid,{values} FROM temp.centraid_index_fts_delete WHERE tab=?1 ORDER BY rowid"),[table as i64])?;
        connection.execute(&format!("INSERT INTO {name}(rowid,{columns}) SELECT rowid,{values} FROM temp.centraid_index_fts_insert WHERE tab=?1 ORDER BY rowid"),[table as i64])?;
    }
    connection.execute_batch("DELETE FROM temp.centraid_index_fts_insert; DELETE FROM temp.centraid_index_fts_delete; DELETE FROM temp.centraid_index_batch;")?;
    Ok(())
}
pub(super) fn put(
    connection: &Connection,
    table: Table,
    rowid: i64,
    values: [&str; 5],
) -> Result<()> {
    if active(connection)? {
        connection.prepare_cached("INSERT INTO temp.centraid_index_fts_insert(tab,rowid,c0,c1,c2,c3,c4) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(tab,rowid) DO UPDATE SET c0=excluded.c0,c1=excluded.c1,c2=excluded.c2,c3=excluded.c3,c4=excluded.c4")?.execute(params![table as i64,rowid,values[0],values[1],values[2],values[3],values[4]])?;
    } else {
        immediate(connection, table, rowid, values, false)?;
    }
    Ok(())
}
pub(super) fn erase(
    connection: &Connection,
    table: Table,
    rowid: i64,
    values: Option<[&str; 5]>,
) -> Result<()> {
    if active(connection)? {
        let pending = connection
            .prepare_cached("DELETE FROM temp.centraid_index_fts_insert WHERE tab=?1 AND rowid=?2")?
            .execute(params![table as i64, rowid])?;
        let physical = values.is_some() && pending == 0;
        let values = values.unwrap_or([""; 5]);
        connection.prepare_cached("INSERT OR IGNORE INTO temp.centraid_index_fts_delete(tab,rowid,c0,c1,c2,c3,c4) SELECT ?1,?2,?3,?4,?5,?6,?7 WHERE ?8")?.execute(params![table as i64,rowid,values[0],values[1],values[2],values[3],values[4],physical])?;
    } else if let Some(values) = values {
        immediate(connection, table, rowid, values, true)?;
    }
    Ok(())
}

fn immediate(
    connection: &Connection,
    table: Table,
    rowid: i64,
    values: [&str; 5],
    delete: bool,
) -> Result<()> {
    let (name, columns, count) = table.names();
    let binds = (1..=count)
        .map(|n| format!("?{}", n + 1))
        .collect::<Vec<_>>()
        .join(",");
    let sql = if delete {
        format!("INSERT INTO {name}({name},rowid,{columns}) VALUES('delete',?1,{binds})")
    } else {
        format!("INSERT INTO {name}(rowid,{columns}) VALUES(?1,{binds})")
    };
    let args = std::iter::once(rusqlite::types::Value::Integer(rowid)).chain(
        values
            .into_iter()
            .take(count)
            .map(|s| rusqlite::types::Value::Text(s.to_owned())),
    );
    connection
        .prepare_cached(&sql)?
        .execute(rusqlite::params_from_iter(args))?;
    Ok(())
}
