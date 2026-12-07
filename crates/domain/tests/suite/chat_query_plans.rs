//! EVERY STATEMENT THE ASSISTANT'S QUERY COMPILER CAN BUILD, held to the query plan: each chat
//! kind × each shape (count, ids, page forward and back, sum, mean) × each filter the kind's fields
//! allow, plus `only`, `omitted` and `except`, explained over the founded schema. A statement may
//! SEARCH; it may walk an index only when it has an ORDER BY the index serves and a LIMIT; none
//! may build a temporary b-tree.

use crate::common;

use std::collections::BTreeSet;

use common::World;
use common::chat_shapes::explained;
use rusqlite::{Connection, OpenFlags};

#[test]
fn every_statement_the_compiler_can_build_searches_and_never_sorts_in_a_temp_tree() {
    let world = World::new("chat-query-plans");
    let connection =
        Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("a file");
    let mut found = BTreeSet::new();
    let shapes = explained(&connection);
    for shape in &shapes {
        let walks_ordered = shape.sql.contains(" ORDER BY ")
            && shape.sql.contains(" LIMIT ")
            && !shape.plan.iter().any(|l| l.detail.contains("TEMP B-TREE"));
        for line in &shape.plan {
            let d = &line.detail;
            let target = d.split_whitespace().nth(1).unwrap_or_default();
            let scan = d.starts_with("SCAN ") && target != "CONSTANT" && !target.starts_with('(');
            let walk = scan && d.contains("INDEX ") && walks_ordered;
            if d.contains("TEMP B-TREE") || (scan && !walk) {
                found.insert(format!("{} | {} | {d}", shape.kind, shape.shape));
            }
        }
    }
    assert!(shapes.len() > 100, "{} statements", shapes.len());
    assert!(
        found.is_empty(),
        "{} findings:\n{}",
        found.len(),
        found.iter().cloned().collect::<Vec<_>>().join("\n")
    );
}
