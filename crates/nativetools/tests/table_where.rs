//! A window read with no predicate reads the whole table, as the core's door does (#1214).

use centraid_assist::native::door::{Door, WindowQuery};
use centraid_nativetools::vaultio::{Handle, SetClock};

#[test]
fn an_empty_predicate_reads_every_row() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let handle = Handle::create(
        &dir.path().join("vault.db"),
        SetClock::at(1_795_687_200_000),
        "table-where",
        "Sam Park",
    )
    .expect("scratch vault founds");

    let rows = handle
        .table_where("concept", "id, kind", "kind", "id", "", &[])
        .expect("an empty predicate reads the table");
    assert!(!rows.is_empty());

    let window = Door::window(
        &handle,
        &WindowQuery {
            table: "budget",
            columns: "category_id, month, amount_minor, carry",
            sort: "month",
            pk: "category_id",
            predicate: "",
            binds: &[],
            limit: 10,
            newest_first: true,
        },
    )
    .expect("the budget window reads");
    assert!(window.rows.is_empty());
}
