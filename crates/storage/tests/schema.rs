use std::{collections::BTreeSet, path::Path};

use rusqlite::Connection;
use scanner_storage::{APPLICATION_ID, SCHEMA_VERSION, StorageError, open};

const FLUTTER_27: &str = include_str!("../../../tests/fixtures/flutter-schema-27/schema.sql");
const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

/// The user-visible schema objects (excluding FTS5 shadow tables and the Rust ledger), as `type name sql`.
fn objects(conn: &Connection) -> BTreeSet<String> {
    let mut stmt = conn.prepare("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL AND NOT (type = 'table' AND name GLOB 'media_items_fts_*') AND name <> 'schema_migrations'").unwrap();
    stmt.query_map([], |r| {
        Ok(format!(
            "{} {} {}",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn pragma(conn: &Connection, name: &str) -> i64 {
    conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_new_database_has_flutter_schema_27_objects_but_one_full_text_update_trigger() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open(&dir.path().join("library.sqlite")).unwrap();
    let flutter = Connection::open_in_memory().unwrap();
    flutter.execute_batch(FLUTTER_27).unwrap();
    let (ours, theirs) = (objects(&conn), objects(&flutter));
    let names = |set: BTreeSet<String>| -> Vec<String> {
        set.into_iter()
            .map(|o| o.split(' ').take(2).collect::<Vec<_>>().join(" "))
            .collect()
    };
    // The only difference (migration 2): MyMediaScanner's two update triggers damage the index.
    assert_eq!(
        names(theirs.difference(&ours).cloned().collect()),
        [
            "trigger media_items_fts_update",
            "trigger media_items_fts_update_insert"
        ]
    );
    assert_eq!(
        names(ours.difference(&theirs).cloned().collect()),
        ["trigger media_items_fts_update"]
    );
    assert_eq!(ours.len(), 36, "19 tables, FTS5, 3 triggers and 13 indexes");
}

#[test]
fn a_new_database_is_marked_as_ours_and_records_its_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    let conn = open(&path).unwrap();
    assert_eq!(pragma(&conn, "application_id"), APPLICATION_ID as i64);
    assert_eq!(pragma(&conn, "user_version"), SCHEMA_VERSION as i64);
    let ledger: Vec<i64> = conn
        .prepare("SELECT version FROM schema_migrations ORDER BY version")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ledger, (1..=i64::from(SCHEMA_VERSION)).collect::<Vec<_>>());
    drop(conn);
    // Reopening applies nothing twice.
    let conn = open(&path).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        i64::from(SCHEMA_VERSION)
    );
}

#[test]
fn full_text_search_follows_inserts_and_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open(&dir.path().join("library.sqlite")).unwrap();
    conn.execute("INSERT INTO media_items (id, barcode, barcode_type, media_type, title, date_added, date_scanned, updated_at) VALUES ('a', '9780141036144', 'isbn13', 'book', 'Nineteen Eighty-Four', 1, 1, 1)", []).unwrap();
    let hits = |c: &Connection| {
        c.query_row(
            "SELECT count(*) FROM media_items_fts WHERE media_items_fts MATCH 'eighty'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(hits(&conn), 1);
    conn.execute("DELETE FROM media_items WHERE id = 'a'", [])
        .unwrap();
    assert_eq!(hits(&conn), 0);
}

#[test]
fn a_flutter_database_is_refused_rather_than_converted_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("flutter.sqlite");
    std::fs::copy(SNAPSHOT_26, &copy).unwrap();
    let before = std::fs::read(&copy).unwrap();
    assert!(matches!(open(&copy), Err(StorageError::NotRustDatabase)));
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        before,
        "a refused file must be left untouched"
    );
}

#[test]
fn another_applications_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.sqlite");
    Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA application_id = 1234; CREATE TABLE t (x);")
        .unwrap();
    assert!(matches!(
        open(&path),
        Err(StorageError::ForeignApplication(1234))
    ));
}

#[test]
fn a_newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    drop(open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .execute("INSERT INTO schema_migrations VALUES (99, 'future', 0)", [])
        .unwrap();
    assert!(matches!(
        open(&path),
        Err(StorageError::NewerSchema {
            found: 99,
            supported: SCHEMA_VERSION
        })
    ));
}

#[test]
fn the_committed_snapshot_is_never_modified() {
    // Guard for every test above: the fixture is only ever copied.
    assert!(!Path::new(&format!("{SNAPSHOT_26}-journal")).exists());
    assert!(!Path::new(&format!("{SNAPSHOT_26}-wal")).exists());
}

/// P1.2: docs/DATA_MODEL.md documents every column of the schema, so the document can't drift from it.
#[test]
fn the_data_model_document_covers_every_column() {
    // Windows checkouts may have CRLF line endings.
    let doc = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/DATA_MODEL.md"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let dir = tempfile::tempdir().unwrap();
    let conn = open(&dir.path().join("library.sqlite")).unwrap();
    let tables: Vec<String> = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'media_items_fts%' ORDER BY name").unwrap()
        .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let mut missing = Vec::new();
    for table in &tables {
        let Some(start) = doc.find(&format!("### `{table}`\n")) else {
            missing.push(table.clone());
            continue;
        };
        let section = &doc[start..];
        let section = &section[..section[4..].find("\n### ").map_or(section.len(), |e| e + 4)];
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        missing.extend(
            columns
                .iter()
                .filter(|c| !section.contains(&format!("| `{c}` |")))
                .map(|c| format!("{table}.{c}")),
        );
    }
    assert!(missing.is_empty(), "not documented: {missing:?}");
}
