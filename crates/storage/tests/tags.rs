//! Tags: making, assigning, removing, renaming and deleting them, and what is logged of it.

use rusqlite::Connection;
use scanner_storage::tags::{self, Renamed};
use scanner_storage::{import_snapshot, open};

const SNAPSHOT_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
const NOW: i64 = 1_900_000_000_000;

/// The populated snapshot: `med-film-1` has tag-fav, and had tag-watch; tag-old ("retired") is
/// deleted.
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

/// The names of the item's tags, as the detail panel shows them.
fn on(conn: &Connection, item: &str) -> Vec<String> {
    let details = scanner_storage::media_items::details(conn, item).unwrap();
    details.unwrap().organised.tags
}

fn assignment(item: &str, tag: &str, operation: &str) -> String {
    let deleted = i32::from(operation == "delete");
    format!(
        r#"media_item_tag {item}|{tag} {operation} {{"media_item_id":"{item}","tag_id":"{tag}","updated_at":{NOW},"deleted":{deleted}}}"#
    )
}

#[test]
fn the_list_has_the_live_tags_and_how_many_items_each_is_on() {
    let (_tmp, conn) = library();
    let listed = |conn: &Connection| -> Vec<(String, String, bool, usize)> {
        let tags = tags::list(conn, "med-film-1").unwrap().into_iter();
        tags.map(|t| (t.id, t.name, t.on_item, t.items)).collect()
    };
    let row = |id: &str, name: &str, on, items| (id.to_string(), name.to_string(), on, items);
    assert_eq!(
        listed(&conn),
        [
            row("tag-fav", "favourite ⭐", true, 2),
            row("tag-watch", "to-watch", false, 1),
        ]
    );
    // An item in the trash isn't counted.
    conn.execute(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-music-1'",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tags (id, name, updated_at) VALUES ('tag-z', 'Zebra', 1), ('tag-a', 'apple', 1)",
        [],
    )
    .unwrap();
    let names: Vec<_> = listed(&conn).into_iter().map(|t| (t.1, t.3)).collect();
    let expected = [
        ("apple", 0),
        ("favourite ⭐", 1),
        ("to-watch", 1),
        ("Zebra", 0),
    ];
    assert_eq!(
        names,
        expected.map(|(name, items)| (name.to_string(), items))
    );
}

#[test]
fn the_collection_has_each_items_live_tags() {
    let (_tmp, mut conn) = library();
    let tagged = |conn: &Connection| -> Vec<(String, Vec<String>)> {
        let items = scanner_storage::media_items::summaries(conn).unwrap();
        let items = items.into_iter().filter(|item| !item.tags.is_empty());
        let mut items: Vec<_> = items.map(|item| (item.id, item.tags)).collect();
        items.sort();
        items
    };
    let has = |item: &str, tags: &[&str]| {
        let tags = tags.iter().map(|tag| tag.to_string()).collect::<Vec<_>>();
        (item.to_string(), tags)
    };
    // The series with tag-watch is on the wishlist, which isn't in the collection.
    assert_eq!(
        tagged(&conn),
        [
            has("med-film-1", &["tag-fav"]),
            has("med-music-1", &["tag-fav"])
        ]
    );
    tags::assign(&mut conn, "tag-watch", "med-film-1", NOW).unwrap();
    assert_eq!(
        tagged(&conn)[0],
        has("med-film-1", &["tag-fav", "tag-watch"])
    );
    tags::delete(&mut conn, "tag-fav", NOW).unwrap();
    assert_eq!(tagged(&conn), [has("med-film-1", &["tag-watch"])]);
    let name = |id: &str, name: &str| (id.to_string(), name.to_string());
    assert_eq!(tags::names(&conn).unwrap(), [name("tag-watch", "to-watch")]);
}

#[test]
fn a_tag_is_assigned_again_and_removed_and_each_is_logged_once() {
    let (_tmp, mut conn) = library();
    assert!(tags::assign(&mut conn, "tag-watch", "med-film-1", NOW).unwrap());
    assert_eq!(on(&conn, "med-film-1"), ["favourite ⭐", "to-watch"]);
    assert!(!tags::assign(&mut conn, "tag-watch", "med-film-1", NOW + 1).unwrap());
    assert!(tags::remove(&mut conn, "tag-watch", "med-film-1", NOW).unwrap());
    assert_eq!(on(&conn, "med-film-1"), ["favourite ⭐"]);
    assert!(!tags::remove(&mut conn, "tag-watch", "med-film-1", NOW + 1).unwrap());
    assert!(!tags::remove(&mut conn, "tag-watch", "med-book-1", NOW + 1).unwrap());
    assert_eq!(
        log(&conn),
        [
            assignment("med-film-1", "tag-watch", "insert"),
            assignment("med-film-1", "tag-watch", "delete"),
        ]
    );
}

#[test]
fn only_a_live_tag_goes_on_a_live_item() {
    let (_tmp, mut conn) = library();
    conn.execute(
        "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        [],
    )
    .unwrap();
    for (tag, item) in [
        ("tag-old", "med-film-1"),
        ("tag-none", "med-film-1"),
        ("tag-fav", "med-none"),
        ("tag-fav", "med-book-1"),
    ] {
        assert!(
            !tags::assign(&mut conn, tag, item, NOW).unwrap(),
            "{tag} {item}"
        );
    }
    for item in ["med-none", "med-book-1"] {
        assert_eq!(tags::add(&mut conn, "New", item, NOW).unwrap(), None);
    }
    assert!(log(&conn).is_empty());
    let made = "SELECT count(*) FROM tags WHERE name = 'New'";
    assert_eq!(conn.query_row(made, [], |r| r.get(0)), Ok(0));
}

#[test]
fn a_new_tag_is_made_and_put_on_the_item() {
    let (_tmp, mut conn) = library();
    let id = tags::add(&mut conn, "  Gift \t", "med-film-1", NOW).unwrap();
    let id = id.unwrap();
    assert_eq!(on(&conn, "med-film-1"), ["favourite ⭐", "Gift"]);
    assert_eq!(
        log(&conn),
        [
            format!(
                r#"tag {id} insert {{"id":"{id}","name":"Gift","colour":null,"updated_at":{NOW},"deleted":0}}"#
            ),
            assignment("med-film-1", &id, "insert"),
        ]
    );
    // The name is there already: that tag is used, and only another case makes another tag.
    let again = tags::add(&mut conn, "Gift", "med-book-1", NOW).unwrap();
    assert_eq!(again.as_ref(), Some(&id));
    let there = tags::add(&mut conn, "Gift", "med-book-1", NOW).unwrap();
    assert_eq!(there.as_ref(), Some(&id), "it is on the item already");
    assert_eq!(log(&conn).len(), 3);
    let lower = tags::add(&mut conn, "gift", "med-book-1", NOW).unwrap();
    assert_ne!(lower, Some(id));
}

#[test]
fn a_deleted_tag_comes_back_without_the_items_it_was_on() {
    let (_tmp, mut conn) = library();
    assert!(tags::delete(&mut conn, "tag-fav", NOW).unwrap());
    assert!(!tags::delete(&mut conn, "tag-fav", NOW + 1).unwrap());
    assert!(on(&conn, "med-film-1").is_empty());
    let tag = |operation: &str, deleted| {
        format!(
            r##"tag tag-fav {operation} {{"id":"tag-fav","name":"favourite ⭐","colour":"#FFAA00","updated_at":{NOW},"deleted":{deleted}}}"##
        )
    };
    assert_eq!(log(&conn), [tag("delete", 1)]);

    let id = tags::add(&mut conn, "favourite ⭐", "med-book-1", NOW).unwrap();
    assert_eq!(id.as_deref(), Some("tag-fav"));
    assert_eq!(on(&conn, "med-book-1"), ["favourite ⭐"]);
    assert!(on(&conn, "med-film-1").is_empty());
    assert!(on(&conn, "med-music-1").is_empty());
    assert_eq!(
        log(&conn)[1..],
        [
            assignment("med-film-1", "tag-fav", "delete"),
            assignment("med-music-1", "tag-fav", "delete"),
            tag("update", 0),
            assignment("med-book-1", "tag-fav", "insert"),
        ]
    );
}

#[test]
fn a_tag_brought_back_for_an_item_that_had_it_just_stays_there() {
    let (_tmp, mut conn) = library();
    tags::delete(&mut conn, "tag-fav", NOW).unwrap();
    conn.execute("DELETE FROM sync_log", []).unwrap();
    tags::add(&mut conn, "favourite ⭐", "med-film-1", NOW).unwrap();
    assert_eq!(on(&conn, "med-film-1"), ["favourite ⭐"]);
    assert!(on(&conn, "med-music-1").is_empty());
    let log = log(&conn);
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[0], assignment("med-music-1", "tag-fav", "delete"));
    assert!(log[1].starts_with("tag tag-fav update "), "{log:?}");
}

#[test]
fn a_tag_is_renamed_unless_the_name_is_taken() {
    let (_tmp, mut conn) = library();
    let mut rename = |tag: &str, name: &str| tags::rename(&mut conn, tag, name, NOW).unwrap();
    assert_eq!(rename("tag-watch", " To-Watch "), Renamed::Done);
    assert_eq!(rename("tag-watch", "To-Watch"), Renamed::Done);
    assert_eq!(rename("tag-watch", "favourite ⭐"), Renamed::Taken);
    assert_eq!(rename("tag-watch", "retired"), Renamed::TakenByDeleted);
    assert_eq!(rename("tag-old", "Other"), Renamed::Gone);
    assert_eq!(rename("tag-none", "Other"), Renamed::Gone);
    assert_eq!(on(&conn, "med-tv-1"), ["To-Watch"]);
    assert_eq!(
        log(&conn),
        [format!(
            r#"tag tag-watch update {{"id":"tag-watch","name":"To-Watch","colour":null,"updated_at":{NOW},"deleted":0}}"#
        )],
        "the same name again changes nothing"
    );
}

#[test]
fn a_tag_that_cannot_be_put_on_the_item_is_not_made() {
    let (_tmp, mut conn) = library();
    conn.execute_batch(
        "CREATE TRIGGER broken BEFORE INSERT ON media_item_tags
         BEGIN SELECT RAISE(ABORT, 'broken'); END",
    )
    .unwrap();
    assert!(tags::add(&mut conn, "Gift", "med-film-1", NOW).is_err());
    let made = "SELECT count(*) FROM tags WHERE name = 'Gift'";
    assert_eq!(conn.query_row(made, [], |r| r.get(0)), Ok(0));
    assert!(log(&conn).is_empty());
}
