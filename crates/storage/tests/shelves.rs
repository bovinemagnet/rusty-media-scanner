//! Shelves: which an item is on, putting it on one and taking it off, and what is logged of it.

use rusqlite::Connection;
use scanner_storage::{import_snapshot, open, shelves};

const SNAPSHOT_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
const NOW: i64 = 1_900_000_000_000;

/// The populated snapshot: `shelf-main` has `med-film-1` at 0 and `med-game-1` at 2, and had
/// `med-book-1` at 1; `shelf-old` is deleted.
fn library() -> (tempfile::TempDir, Connection) {
    let tmp = tempfile::tempdir().unwrap();
    // Only ever a copy of the committed fixture is opened.
    let source = tmp.path().join("backup.sqlite");
    std::fs::copy(SNAPSHOT_27, &source).unwrap();
    let staged = import_snapshot(&source, &tmp.path().join("migration")).unwrap();
    let conn = open(&staged.staging).unwrap();
    conn.execute("DELETE FROM sync_log", []).unwrap();
    (tmp, conn)
}

/// Each logged change as "entity id operation payload".
fn log(conn: &Connection) -> Vec<String> {
    conn.prepare(
        "SELECT entity_type || ' ' || entity_id || ' ' || operation || ' ' || payload_json
         FROM sync_log ORDER BY rowid",
    )
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn place(shelf: &str, item: &str, operation: &str, position: i64) -> String {
    let deleted = i32::from(operation == "delete");
    format!(
        r#"shelf_item {shelf}|{item} {operation} {{"shelf_id":"{shelf}","media_item_id":"{item}","position":{position},"updated_at":{NOW},"deleted":{deleted}}}"#
    )
}

/// The names of the item's shelves, as the detail panel shows them.
fn on(conn: &Connection, item: &str) -> Vec<String> {
    let details = scanner_storage::media_items::details(conn, item).unwrap();
    details.unwrap().organised.shelves
}

#[test]
fn the_list_has_the_live_shelves_and_how_many_items_each_has() {
    let (_tmp, conn) = library();
    let listed = |conn: &Connection| -> Vec<(String, bool, usize)> {
        let shelves = shelves::list(conn, "med-film-1").unwrap().into_iter();
        shelves.map(|s| (s.name, s.has_item, s.items)).collect()
    };
    let row = |name: &str, has, items| (name.to_string(), has, items);
    assert_eq!(listed(&conn), [row("Fixture Shelf ✨", true, 2)]);
    // Two may have one name. The order is the detail panel's: their own, then by name. An item in
    // the trash isn't counted.
    conn.execute_batch(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-game-1';
         INSERT INTO shelves (id, name, sort_order, updated_at)
         VALUES ('z', 'Zebra', 0, 1), ('a2', 'apple', 0, 1), ('a1', 'apple', 0, 1), ('f', 'Zed', -1, 1);",
    )
    .unwrap();
    assert_eq!(
        listed(&conn),
        [
            row("Zed", false, 0),
            row("apple", false, 0),
            row("apple", false, 0),
            row("Fixture Shelf ✨", true, 1),
            row("Zebra", false, 0),
        ]
    );
}

#[test]
fn an_item_goes_to_the_end_of_a_shelf_and_each_change_is_logged_once() {
    let (_tmp, mut conn) = library();
    // It was there at 1; the last is at 2, though there are only two.
    assert!(shelves::put(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    assert!(!shelves::put(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    assert_eq!(on(&conn, "med-book-1"), ["Fixture Shelf ✨"]);
    // The log has the place it had, and not 0 (MyMediaScanner's correction a725195, #174).
    assert!(shelves::take_off(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    assert!(!shelves::take_off(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    assert!(on(&conn, "med-book-1").is_empty());
    assert_eq!(
        log(&conn),
        [
            place("shelf-main", "med-book-1", "insert", 3),
            place("shelf-main", "med-book-1", "delete", 3),
        ]
    );
    // What is in the trash keeps its place, and the next goes after it.
    conn.execute(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-game-1'",
        [],
    )
    .unwrap();
    assert!(shelves::put(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    assert_eq!(
        log(&conn)[2],
        place("shelf-main", "med-book-1", "insert", 3)
    );
}

#[test]
fn nothing_is_put_on_or_from_what_is_gone() {
    let (_tmp, mut conn) = library();
    assert!(!shelves::put(&mut conn, "shelf-old", "med-film-1", NOW).unwrap());
    assert!(!shelves::put(&mut conn, "nowhere", "med-film-1", NOW).unwrap());
    conn.execute(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        [],
    )
    .unwrap();
    assert!(!shelves::put(&mut conn, "shelf-main", "med-book-1", NOW).unwrap());
    let made = shelves::create(&mut conn, "Hall", "med-book-1", NOW).unwrap();
    assert_eq!(made, None);
    let shelves = shelves::list(&conn, "med-film-1").unwrap();
    assert_eq!(shelves.len(), 1, "no shelf was made for it");
    assert!(log(&conn).is_empty());
}

#[test]
fn a_new_shelf_is_made_with_the_item_on_it() {
    let (_tmp, mut conn) = library();
    let made = shelves::create(&mut conn, "  Hall ", "med-book-1", NOW).unwrap();
    let id = made.unwrap();
    assert_eq!(on(&conn, "med-book-1"), ["Hall"]);
    let shelf = format!(
        r#"shelf {id} insert {{"id":"{id}","name":"Hall","description":null,"sort_order":0,"updated_at":{NOW},"deleted":0}}"#
    );
    assert_eq!(log(&conn), [shelf, place(&id, "med-book-1", "insert", 0)]);
    // Names aren't unique, as in MyMediaScanner: "Top" may be in two rooms.
    let again = shelves::create(&mut conn, "Hall", "med-book-1", NOW).unwrap();
    assert_ne!(again, Some(id));
    assert_eq!(on(&conn, "med-book-1"), ["Hall", "Hall"]);
}
