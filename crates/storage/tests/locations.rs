//! Locations: the tree, also of damaged rows, changing it, an item's location, and what is logged.

use rusqlite::Connection;
use scanner_storage::locations::{self, Moved};
use scanner_storage::{import_snapshot, media_items, open};

const SNAPSHOT_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
const NOW: i64 = 1_900_000_000_000;

/// The populated snapshot: `loc-shelf`, with `med-film-1`, is in `loc-root`; `loc-old` is deleted.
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

/// A library whose only locations are these: ID, parent and whether it is deleted. Each is named by
/// its ID.
fn library_of(rows: &[(&str, Option<&str>, bool)]) -> (tempfile::TempDir, Connection) {
    let (tmp, conn) = library();
    conn.execute("DELETE FROM locations", []).unwrap();
    for (id, parent, deleted) in rows {
        conn.execute(
            "INSERT INTO locations (id, parent_id, name, updated_at, deleted) VALUES (?1, ?2, ?1, 1, ?3)",
            (id, parent, deleted),
        )
        .unwrap();
    }
    (tmp, conn)
}

/// Each logged change as "entity id operation".
fn log(conn: &Connection) -> Vec<String> {
    let sql =
        "SELECT entity_type || ' ' || entity_id || ' ' || operation FROM sync_log ORDER BY rowid";
    let mut read = conn.prepare(sql).unwrap();
    let rows = read.query_map([], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

fn payloads(conn: &Connection) -> Vec<String> {
    let mut read = conn
        .prepare("SELECT payload_json FROM sync_log ORDER BY rowid")
        .unwrap();
    let rows = read.query_map([], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// The tree in order, each name with a dot for every place it is in.
fn tree(conn: &Connection) -> Vec<String> {
    let listed = locations::list(conn).unwrap().into_iter();
    listed.map(|l| ".".repeat(l.depth) + &l.name).collect()
}

fn path(conn: &Connection, item: &str) -> Option<Vec<String>> {
    let details = media_items::details(conn, item).unwrap();
    details.unwrap().organised.location
}

#[test]
fn the_tree_has_the_live_places_in_order_and_how_many_items_each_has() {
    let (_tmp, conn) = library();
    assert_eq!(tree(&conn), ["Fixture Living Room 🛋", ".Fixture Shelf A"]);
    // Their own order, then by name. Two may have one name. What is in the trash isn't counted, and
    // what is on the wishlist is.
    conn.execute_batch(
        "INSERT INTO locations (id, parent_id, name, sort_order, updated_at) VALUES
         ('z', NULL, 'Zebra', 0, 1), ('a2', NULL, 'attic', 0, 1), ('a1', NULL, 'attic', 0, 1),
         ('first', NULL, 'Zed', -1, 1), ('box', 'loc-shelf', 'Box', 0, 1), ('b', 'a2', 'Below', 0, 1);
         UPDATE media_items SET location_id = 'loc-shelf' WHERE id IN ('med-book-1', 'med-tv-1');
         UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1';",
    )
    .unwrap();
    assert_eq!(
        tree(&conn),
        [
            "Zed",
            "attic",
            "attic",
            ".Below",
            "Fixture Living Room 🛋",
            ".Fixture Shelf A",
            "..Box",
            "Zebra"
        ]
    );
    let listed = locations::list(&conn).unwrap();
    let shelf = listed.iter().find(|l| l.id == "loc-shelf").unwrap();
    assert_eq!(
        (shelf.parent.as_deref(), shelf.items),
        (Some("loc-root"), 2)
    );
    assert!(
        listed
            .iter()
            .filter(|l| l.id != "loc-shelf")
            .all(|l| l.items == 0)
    );
}

#[test]
fn damaged_rows_hide_no_place() {
    // Under a deleted one: at the nearest live one above that, or at the top. So is one whose parent
    // isn't there.
    let (_tmp, conn) = library_of(&[
        ("a", None, false),
        ("b", Some("a"), true),
        ("c", Some("b"), true),
        ("d", Some("c"), false),
        ("e", Some("gone"), false),
        ("f", None, true),
        ("g", Some("f"), false),
    ]);
    assert_eq!(tree(&conn), ["a", ".d", "e", "g"]);
    // A circle opens at the member with the first ID, also one that goes through a deleted place.
    let (_tmp, conn) = library_of(&[
        ("me", Some("me"), false),
        ("x", Some("z"), false),
        ("y", Some("x"), false),
        ("z", Some("y"), false),
        ("in", Some("y"), false),
        ("p", Some("q"), false),
        ("q", Some("p"), true),
    ]);
    assert_eq!(tree(&conn), ["me", "p", "x", ".y", "..in", "..z"]);
}

#[test]
fn a_very_deep_tree_is_read_and_changed() {
    let (_tmp, mut conn) = library_of(&[]);
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19999)
         INSERT INTO locations (id, parent_id, name, updated_at)
         SELECT printf('%05d', i), CASE WHEN i > 0 THEN printf('%05d', i - 1) END, 'x', 1 FROM n",
    )
    .unwrap();
    let listed = locations::list(&conn).unwrap();
    assert_eq!((listed.len(), listed[19_999].depth), (20_000, 19_999));
    let moved = locations::move_to(&mut conn, "00000", Some("19999"), NOW).unwrap();
    assert_eq!(moved, Moved::Inside);
}

#[test]
fn a_place_is_made_renamed_and_moved_and_each_change_is_logged_as_mymediascanner_does() {
    let (_tmp, mut conn) = library();
    let id = locations::make(&mut conn, "  Box 3 ", Some("loc-shelf"), NOW)
        .unwrap()
        .unwrap();
    assert_eq!(
        tree(&conn),
        ["Fixture Living Room 🛋", ".Fixture Shelf A", "..Box 3"]
    );
    assert!(locations::rename(&mut conn, &id, " Box 4", NOW + 1).unwrap());
    assert_eq!(
        locations::move_to(&mut conn, &id, None, NOW + 2).unwrap(),
        Moved::Done
    );
    assert_eq!(
        tree(&conn),
        ["Box 4", "Fixture Living Room 🛋", ".Fixture Shelf A"]
    );
    let row = |parent: &str, name: &str, at: i64| {
        format!(
            r#"{{"id":"{id}","parent_id":{parent},"name":"{name}","sort_order":0,"updated_at":{at},"deleted":0}}"#
        )
    };
    assert_eq!(
        payloads(&conn),
        [
            row(r#""loc-shelf""#, "Box 3", NOW),
            row(r#""loc-shelf""#, "Box 4", NOW + 1),
            row("null", "Box 4", NOW + 2),
        ]
    );
    let of = |operation: &str| format!("location {id} {operation}");
    assert_eq!(log(&conn), [of("insert"), of("update"), of("update")]);
    // What is as it was wished already is neither written nor logged, nor is what has gone.
    assert!(!locations::rename(&mut conn, &id, "Box 4", NOW).unwrap());
    assert!(!locations::rename(&mut conn, "loc-old", "Shed", NOW).unwrap());
    assert_eq!(
        locations::move_to(&mut conn, &id, None, NOW).unwrap(),
        Moved::Done
    );
    for (place, to) in [
        ("loc-old", None),
        (id.as_str(), Some("loc-old")),
        (&id, Some("none")),
    ] {
        assert_eq!(
            locations::move_to(&mut conn, place, to, NOW).unwrap(),
            Moved::Gone
        );
    }
    for parent in ["loc-old", "none"] {
        assert_eq!(
            locations::make(&mut conn, "Lost", Some(parent), NOW).unwrap(),
            None
        );
    }
    assert_eq!(log(&conn).len(), 3);
}

#[test]
fn no_place_goes_into_itself() {
    let rows = [
        ("a", None, false),
        ("b", Some("a"), false),
        ("gone", Some("b"), true),
        ("c", Some("gone"), false),
        ("other", None, false),
    ];
    let (_tmp, mut conn) = library_of(&rows);
    for to in ["a", "b", "c"] {
        assert_eq!(
            locations::move_to(&mut conn, "a", Some(to), NOW).unwrap(),
            Moved::Inside
        );
    }
    assert!(log(&conn).is_empty());
    assert_eq!(
        locations::move_to(&mut conn, "a", Some("other"), NOW).unwrap(),
        Moved::Done
    );
    assert_eq!(tree(&conn), ["other", ".a", "..b", "...c"]);
}

#[test]
fn a_move_within_a_circle_ends_the_circle() {
    // `b` is shown in `a`, which has `b` as its parent; `c` is in `a`.
    let rows = [
        ("a", Some("b"), false),
        ("b", Some("a"), false),
        ("c", Some("a"), false),
    ];
    let (_tmp, mut conn) = library_of(&rows);
    assert_eq!(tree(&conn), ["a", ".b", ".c"]);
    assert_eq!(
        locations::move_to(&mut conn, "b", Some("c"), NOW).unwrap(),
        Moved::Done
    );
    assert_eq!(tree(&conn), ["a", ".c", "..b"]);
    let parent = "SELECT parent_id FROM locations WHERE id = 'a'";
    assert_eq!(
        conn.query_row(parent, [], |r| r.get::<_, Option<String>>(0))
            .unwrap(),
        None
    );
    assert_eq!(log(&conn), ["location a update", "location b update"]);
}

#[test]
fn what_is_in_a_deleted_place_moves_up_and_its_items_have_none() {
    let (_tmp, mut conn) = library();
    conn.execute_batch(
        "INSERT INTO locations (id, parent_id, name, updated_at) VALUES
         ('box', 'loc-shelf', 'Box', 1), ('slot', 'box', 'Slot', 1), ('bag', 'loc-shelf', 'Bag', 1);
         UPDATE media_items SET location_id = 'loc-shelf' WHERE id IN ('med-book-1', 'med-tv-1');
         UPDATE media_items SET location_id = 'box' WHERE id = 'med-game-1';
         UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1';",
    )
    .unwrap();
    assert!(locations::delete(&mut conn, "loc-shelf", NOW).unwrap());
    assert_eq!(
        tree(&conn),
        ["Fixture Living Room 🛋", ".Bag", ".Box", "..Slot"]
    );
    // Those in the trash and on the wishlist too: one that comes back has no place that is gone.
    assert_eq!(
        log(&conn),
        [
            "location bag update",
            "location box update",
            "media_item med-book-1 update",
            "media_item med-film-1 update",
            "media_item med-tv-1 update",
            "location loc-shelf delete",
        ]
    );
    let last = payloads(&conn).pop().unwrap();
    assert_eq!(
        last,
        format!(
            r#"{{"id":"loc-shelf","parent_id":"loc-root","name":"Fixture Shelf A","sort_order":1,"updated_at":{NOW},"deleted":1}}"#
        )
    );
    let left = "SELECT group_concat(id || ' ' || updated_at) FROM media_items WHERE location_id IS NOT NULL";
    let left: String = conn.query_row(left, [], |r| r.get(0)).unwrap();
    assert!(
        left.starts_with("med-game-1 ") && left != format!("med-game-1 {NOW}"),
        "{left}"
    );
    // One in the trash is still found by no search.
    let title: String = conn
        .query_row(
            "SELECT title FROM media_items WHERE id = 'med-book-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let word = title.split_whitespace().nth(1).unwrap();
    let found = media_items::search_ids(&conn, word).unwrap();
    assert!(!found.contains(&"med-book-1".to_string()), "{found:?}");
    // At the top, what was in it goes to the top. Deleted already, nothing happens.
    assert!(locations::delete(&mut conn, "loc-root", NOW).unwrap());
    assert_eq!(tree(&conn), ["Bag", "Box", ".Slot"]);
    let logged = log(&conn).len();
    assert!(!locations::delete(&mut conn, "loc-root", NOW).unwrap());
    assert_eq!(log(&conn).len(), logged);
}

#[test]
fn a_delete_that_fails_half_way_changes_nothing() {
    let (_tmp, mut conn) = library();
    conn.execute_batch(
        "INSERT INTO locations (id, parent_id, name, updated_at) VALUES ('box', 'loc-shelf', 'Box', 1);
         CREATE TRIGGER fail BEFORE INSERT ON sync_log WHEN NEW.operation = 'delete'
         BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
    )
    .unwrap();
    let before = tree(&conn);
    assert!(locations::delete(&mut conn, "loc-shelf", NOW).is_err());
    assert_eq!(tree(&conn), before);
    assert!(path(&conn, "med-film-1").is_some());
    assert!(log(&conn).is_empty());
}

#[test]
fn an_item_is_put_in_a_place_and_taken_out() {
    let (_tmp, mut conn) = library();
    assert!(locations::put(&mut conn, "med-book-1", Some("loc-root"), NOW).unwrap());
    assert_eq!(
        path(&conn, "med-book-1").unwrap(),
        ["Fixture Living Room 🛋"]
    );
    assert_eq!(log(&conn), ["media_item med-book-1 update"]);
    let logged = payloads(&conn).remove(0);
    assert!(logged.contains(r#""location_id":"loc-root""#), "{logged}");
    assert!(
        logged.contains(&format!(r#""updated_at":{NOW}"#)),
        "{logged}"
    );
    assert!(locations::put(&mut conn, "med-book-1", None, NOW).unwrap());
    assert_eq!(path(&conn, "med-book-1"), None);
    // The same again is as it was wished. With one of them gone it isn't. Neither changes anything.
    assert!(locations::put(&mut conn, "med-book-1", None, NOW).unwrap());
    assert!(locations::put(&mut conn, "med-film-1", Some("loc-shelf"), NOW).unwrap());
    assert!(!locations::put(&mut conn, "med-book-1", Some("loc-old"), NOW).unwrap());
    conn.execute(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        [],
    )
    .unwrap();
    for to in [None, Some("loc-root")] {
        assert!(!locations::put(&mut conn, "med-book-1", to, NOW).unwrap());
    }
    let of = |item| locations::of_item(&conn, item).unwrap();
    assert_eq!(
        (of("med-film-1").as_deref(), of("med-book-1")),
        (Some("loc-shelf"), None)
    );
    assert_eq!(log(&conn).len(), 2);
}

#[test]
fn an_items_path_leaves_out_the_deleted_places_above_it() {
    let (_tmp, conn) = library();
    conn.execute_batch(
        "UPDATE locations SET parent_id = 'loc-old' WHERE id = 'loc-shelf';
         UPDATE locations SET parent_id = 'loc-root' WHERE id = 'loc-old';",
    )
    .unwrap();
    assert_eq!(
        path(&conn, "med-film-1").unwrap(),
        ["Fixture Living Room 🛋", "Fixture Shelf A"]
    );
    // Its own is named all the same, because the item still says so.
    conn.execute(
        "UPDATE media_items SET location_id = 'loc-old' WHERE id = 'med-film-1'",
        [],
    )
    .unwrap();
    assert_eq!(
        path(&conn, "med-film-1").unwrap(),
        ["Fixture Living Room 🛋", "Fixture Garage"]
    );
}
