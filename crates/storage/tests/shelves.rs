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

/// Puts the items on a new shelf at these places, some of which are the same.
fn shelf_with(conn: &Connection, shelf: &str, places: &[(&str, i64)]) {
    conn.execute(
        "INSERT INTO shelves (id, name, updated_at) VALUES (?1, ?1, 1)",
        [shelf],
    )
    .unwrap();
    for (item, position) in places {
        conn.execute(
            "INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at) VALUES (?1, ?2, ?3, 1)",
            (shelf, item, position),
        )
        .unwrap();
    }
}

fn trash(conn: &Connection, item: &str, deleted: bool) {
    conn.execute(
        "UPDATE media_items SET deleted = ?2 WHERE id = ?1",
        (item, deleted),
    )
    .unwrap();
}

/// The IDs of the items that a shelf shows, in order.
fn order(conn: &Connection, shelf: &str) -> Vec<String> {
    let items = shelves::contents(conn, shelf).unwrap().into_iter();
    items.map(|item| item.id).collect()
}

/// Every row that is on a shelf, the trash too, as "item position updated".
fn rows(conn: &Connection, shelf: &str) -> Vec<String> {
    conn.prepare(
        "SELECT media_item_id || ' ' || position || ' ' || updated_at FROM shelf_items
         WHERE shelf_id = ?1 AND deleted = 0 ORDER BY position, media_item_id",
    )
    .unwrap()
    .query_map([shelf], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

#[test]
fn a_shelf_shows_its_items_in_order_without_the_trash_and_says_which_are_wished_for() {
    let (_tmp, conn) = library();
    shelf_with(
        &conn,
        "s",
        &[
            ("med-tv-1", 0),
            ("med-game-1", 5),
            ("med-film-2", 6),
            ("med-film-1", 5),
        ],
    );
    let shown: Vec<_> = (shelves::contents(&conn, "s").unwrap().into_iter())
        .map(|i| {
            (
                i.id,
                i.item.title,
                i.item.media_type,
                i.item.year,
                i.item.wishlist,
            )
        })
        .collect();
    let item = |id: &str, title: &str, kind: &str, year, wished| {
        (id.into(), title.into(), kind.into(), year, wished)
    };
    // `med-film-2` is in the trash. Two are at 5: the IDs decide, so that they never change places.
    assert_eq!(
        shown,
        [
            item("med-tv-1", "Fixture Series 📺", "tv", None, true),
            item(
                "med-film-1",
                "Fixture Film 千と千尋 Café",
                "film",
                Some(2001),
                false
            ),
            item("med-game-1", "Fixture Game", "game", None, false),
        ]
    );
    // What was taken off isn't shown, and a deleted shelf shows nothing.
    assert_eq!(order(&conn, "shelf-main"), ["med-film-1", "med-game-1"]);
    conn.execute("UPDATE shelves SET deleted = 1", []).unwrap();
    assert!(order(&conn, "s").is_empty());
}

#[test]
fn an_item_moves_before_another_or_to_the_end_and_only_what_moved_is_logged() {
    let (_tmp, mut conn) = library();
    let four = ["med-book-1", "med-film-1", "med-game-1", "med-music-1"];
    let places: Vec<_> = four.into_iter().zip(0..).collect();
    shelf_with(&conn, "s", &places);
    assert!(shelves::move_to(&mut conn, "s", "med-game-1", Some("med-film-1"), NOW).unwrap());
    assert_eq!(
        rows(&conn, "s"),
        [
            "med-book-1 0 1".to_string(),
            format!("med-game-1 1 {NOW}"),
            format!("med-film-1 2 {NOW}"),
            "med-music-1 3 1".to_string(),
        ]
    );
    // MyMediaScanner logs the whole shelf each time, as updates.
    assert_eq!(
        log(&conn),
        [
            place("s", "med-game-1", "update", 1),
            place("s", "med-film-1", "update", 2),
        ]
    );
    assert!(shelves::move_to(&mut conn, "s", "med-book-1", None, NOW).unwrap());
    let end = ["med-game-1", "med-film-1", "med-music-1", "med-book-1"];
    assert_eq!(order(&conn, "s"), end);
    // One that is taken off is logged where it was moved to.
    conn.execute("DELETE FROM sync_log", []).unwrap();
    assert!(shelves::take_off(&mut conn, "s", "med-book-1", NOW).unwrap());
    assert_eq!(log(&conn), [place("s", "med-book-1", "delete", 3)]);
}

#[test]
fn a_move_that_changes_nothing_or_names_what_is_not_there_writes_nothing() {
    let (_tmp, mut conn) = library();
    shelf_with(&conn, "s", &[("med-book-1", 0), ("med-film-1", 1)]);
    let before = rows(&conn, "s");
    for (shelf, item, to) in [
        ("s", "med-book-1", Some("med-film-1")),
        ("s", "med-film-1", None),
        ("s", "med-film-1", Some("med-film-1")),
        // Not on this shelf, or on none.
        ("s", "med-game-1", Some("med-film-1")),
        ("s", "med-film-1", Some("med-game-1")),
        ("shelf-main", "med-book-1", None),
        ("nowhere", "med-book-1", None),
    ] {
        assert!(
            !shelves::move_to(&mut conn, shelf, item, to, NOW).unwrap(),
            "{shelf} {item} {to:?}"
        );
    }
    conn.execute("UPDATE shelves SET deleted = 1", []).unwrap();
    assert!(!shelves::move_to(&mut conn, "s", "med-film-1", Some("med-book-1"), NOW).unwrap());
    assert_eq!(rows(&conn, "s"), before);
    assert!(log(&conn).is_empty());
}

#[test]
fn a_move_closes_gaps_and_changes_the_order_of_no_others() {
    let (_tmp, mut conn) = library();
    // As an import may have them: several at 0, and a gap.
    shelf_with(
        &conn,
        "s",
        &[
            ("med-music-1", 0),
            ("med-game-1", 0),
            ("med-book-1", 0),
            ("med-film-1", 7),
        ],
    );
    let before = ["med-book-1", "med-game-1", "med-music-1", "med-film-1"];
    assert_eq!(order(&conn, "s"), before);
    assert!(shelves::move_to(&mut conn, "s", "med-film-1", Some("med-book-1"), NOW).unwrap());
    assert_eq!(
        rows(&conn, "s"),
        ["med-film-1", "med-book-1", "med-game-1", "med-music-1"]
            .iter()
            .zip(0..)
            .map(|(item, position)| format!("{item} {position} {NOW}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(log(&conn).len(), 4);
}

#[test]
fn a_move_leaves_what_was_taken_off_as_it_is() {
    let (_tmp, mut conn) = library();
    // `med-book-1` was taken off from between these two.
    let taken_off = "SELECT position || ' ' || updated_at || ' ' || deleted FROM shelf_items
                     WHERE media_item_id = 'med-book-1'";
    let read =
        |conn: &Connection| -> String { conn.query_row(taken_off, [], |r| r.get(0)).unwrap() };
    let before = read(&conn);
    assert!(shelves::move_to(&mut conn, "shelf-main", "med-film-1", None, NOW).unwrap());
    assert_eq!(
        log(&conn),
        [
            place("shelf-main", "med-game-1", "update", 0),
            place("shelf-main", "med-film-1", "update", 1),
        ]
    );
    assert_eq!(read(&conn), before);
}

#[test]
fn what_is_in_the_trash_stays_on_its_shelf_through_a_move() {
    let (_tmp, mut conn) = library();
    let four = ["med-book-1", "med-film-1", "med-game-1", "med-music-1"];
    let places: Vec<_> = four.into_iter().zip(0..).collect();
    shelf_with(&conn, "s", &places);
    trash(&conn, "med-film-1", true);
    assert!(shelves::move_to(&mut conn, "s", "med-music-1", Some("med-book-1"), NOW).unwrap());
    assert_eq!(
        order(&conn, "s"),
        ["med-music-1", "med-book-1", "med-game-1"]
    );
    trash(&conn, "med-film-1", false);
    let restored = ["med-music-1", "med-book-1", "med-film-1", "med-game-1"];
    assert_eq!(order(&conn, "s"), restored);
    // One in the trash is moved by nobody.
    trash(&conn, "med-film-1", true);
    assert!(!shelves::move_to(&mut conn, "s", "med-film-1", None, NOW + 1).unwrap());
    assert!(!shelves::move_to(&mut conn, "s", "med-game-1", Some("med-film-1"), NOW + 1).unwrap());
}

#[test]
fn a_shelf_is_made_renamed_and_deleted_and_its_items_stay() {
    let (_tmp, mut conn) = library();
    let row = |id: &str, operation: &str, name: &str, description: &str, updated: i64| {
        let deleted = i32::from(operation == "delete");
        format!(
            r#"shelf {id} {operation} {{"id":"{id}","name":"{name}","description":{description},"sort_order":0,"updated_at":{updated},"deleted":{deleted}}}"#
        )
    };
    let attic = shelves::make(&mut conn, " Attic ", "  ", NOW).unwrap();
    let hall = shelves::make(&mut conn, "Hall", " By the door ", NOW).unwrap();
    let listed = shelves::list(&conn, "med-film-1").unwrap();
    let said: Vec<_> = (listed.iter().map(|s| (&*s.name, s.description.as_deref()))).collect();
    assert_eq!(
        said,
        [
            ("Attic", None),
            ("Fixture Shelf ✨", Some("Synthetic shelf")),
            ("Hall", Some("By the door")),
        ]
    );
    assert!(shelves::rename(&mut conn, "shelf-main", " Lounge ", NOW + 1).unwrap());
    // The same name again is no change, and what is gone has none.
    assert!(!shelves::rename(&mut conn, "shelf-main", "Lounge", NOW + 2).unwrap());
    assert!(!shelves::rename(&mut conn, "shelf-old", "Lounge", NOW + 2).unwrap());
    assert!(shelves::delete(&mut conn, "shelf-main", NOW + 3).unwrap());
    assert!(!shelves::delete(&mut conn, "shelf-main", NOW + 4).unwrap());
    let synthetic = r#""Synthetic shelf""#;
    assert_eq!(
        log(&conn),
        [
            row(&attic, "insert", "Attic", "null", NOW),
            row(&hall, "insert", "Hall", r#""By the door""#, NOW),
            row("shelf-main", "update", "Lounge", synthetic, NOW + 1),
            row("shelf-main", "delete", "Lounge", synthetic, NOW + 3),
        ]
    );
    // Only the shelf is marked, as in MyMediaScanner.
    assert!(on(&conn, "med-film-1").is_empty());
    assert_eq!(rows(&conn, "shelf-main").len(), 2);
}
