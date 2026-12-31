use std::path::Path;

use rusqlite::Connection;
use scanner_domain::lookup::Found;
use scanner_storage::{
    Database, Entity, ItemMetadata, NewMediaItem, Operation, import_snapshot, media_items, sync_log,
};

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

fn imported(dir: &Path) -> std::path::PathBuf {
    let source = dir.join("backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &source).unwrap();
    import_snapshot(&source, &dir.join("migration"))
        .unwrap()
        .staging
}

fn album() -> NewMediaItem {
    NewMediaItem {
        barcode: "5099749534728".into(),
        barcode_type: "ean13".into(),
        media_type: "music".into(),
        title: "Homogenic".into(),
        year: Some(1997),
        ..Default::default()
    }
}

fn log(conn: &Connection, entity_id: &str) -> Vec<(String, String, i64, String)> {
    conn.prepare("SELECT entity_type, operation, created_at, payload_json FROM sync_log WHERE entity_id = ?1 ORDER BY created_at, rowid").unwrap()
        .query_map([entity_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn payloads_match_what_flutter_wrote_byte_for_byte() {
    // For every logged entity, the newest Flutter payload describes the row as it now stands.
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let latest: Vec<(String, String, String, String)> = conn.prepare(
        "SELECT entity_type, entity_id, operation, payload_json FROM sync_log s WHERE rowid = (SELECT rowid FROM sync_log t WHERE t.entity_type = s.entity_type AND t.entity_id = s.entity_id ORDER BY created_at DESC, rowid DESC LIMIT 1) ORDER BY entity_type, entity_id").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
    assert!(latest.len() >= 20, "{}", latest.len());
    let mut types = std::collections::BTreeSet::new();
    for (entity_type, id, operation, flutter) in latest {
        let entity = Entity::ALL
            .into_iter()
            .find(|e| e.entity_type() == entity_type)
            .unwrap_or_else(|| panic!("unknown {entity_type}"));
        let operations = [Operation::Insert, Operation::Update, Operation::Delete];
        assert!(operations.iter().any(|o| o.as_str() == operation));
        // The one difference, which MyMediaScanner has corrected since (a725195, #174): an item
        // taken off a shelf was logged at 0, while its row kept the place it had.
        let flutter = match id.as_str() {
            "shelf-main|med-book-1" => flutter.replace(r#""position":0"#, r#""position":1"#),
            _ => flutter,
        };
        assert_eq!(
            sync_log::payload(&conn, entity, &id).unwrap(),
            flutter,
            "{entity_type} {id}"
        );
        types.insert(entity_type);
    }
    assert_eq!(types.len(), 9, "{types:?}");
}

#[test]
fn adding_an_item_logs_an_insert_with_its_full_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let id = media_items::add(&mut conn, &album(), 1_800_000_000_000).unwrap();
    assert_eq!(id.len(), 36);
    assert_eq!(&id[14..15], "7", "UUID v7, as MyMediaScanner uses");
    let entries = log(&conn, &id);
    assert_eq!(entries.len(), 1);
    let (entity_type, operation, created_at, payload) = &entries[0];
    assert_eq!(
        (entity_type.as_str(), operation.as_str(), *created_at),
        ("media_item", "insert", 1_800_000_000_000)
    );
    let json: serde_json::Value = serde_json::from_str(payload).unwrap();
    assert_eq!(json["title"], "Homogenic");
    assert_eq!(json["year"], 1997);
    assert_eq!(json["genres"], "[]", "JSON text stays a string");
    assert_eq!(json["date_added"], 1_800_000_000_000_i64);
    assert_eq!(json["deleted"], 0);
    assert!(json.get("synced_at").is_none());
    let row: (String, i64) = conn
        .query_row(
            "SELECT id, synced FROM sync_log WHERE entity_id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((&row.0[14..15], row.1), ("7", 0));
    assert_eq!(
        media_items::list(&conn)
            .unwrap()
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        ["Homogenic"]
    );
}

#[test]
fn renaming_and_soft_deleting_log_updates_and_keep_search_in_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let id = media_items::add(&mut conn, &album(), 1_800_000_000_000).unwrap();
    assert!(
        media_items::rename(&mut conn, &id, "Homogenic (Remastered)", 1_800_000_000_100).unwrap()
    );
    assert_eq!(media_items::search(&conn, "remastered").unwrap().len(), 1);
    assert_eq!(
        media_items::search(&conn, "homogenic").unwrap().len(),
        1,
        "a word the old and new titles share stays searchable"
    );
    assert!(media_items::soft_delete(&mut conn, &id, 1_800_000_000_200).unwrap());
    assert!(
        media_items::search(&conn, "remastered").unwrap().is_empty(),
        "deleted items leave search"
    );
    assert!(media_items::list(&conn).unwrap().iter().all(|r| r.id != id));
    let ops: Vec<(String, i64)> = log(&conn, &id).into_iter().map(|e| (e.1, e.2)).collect();
    assert_eq!(
        ops,
        [
            ("insert".into(), 1_800_000_000_000),
            ("update".into(), 1_800_000_000_100),
            ("delete".into(), 1_800_000_000_200)
        ]
    );
    let last: serde_json::Value = serde_json::from_str(&log(&conn, &id)[2].3).unwrap();
    assert_eq!(
        (
            last["deleted"].as_i64(),
            last["updated_at"].as_i64(),
            last["title"].as_str()
        ),
        (
            Some(1),
            Some(1_800_000_000_200),
            Some("Homogenic (Remastered)")
        )
    );
    // A missing item changes nothing and logs nothing.
    let before = conn
        .query_row("SELECT count(*) FROM sync_log", [], |r| r.get::<_, i64>(0))
        .unwrap();
    assert!(!media_items::rename(&mut conn, "no-such-item", "x", 1).unwrap());
    assert!(!media_items::soft_delete(&mut conn, "no-such-item", 1).unwrap());
    assert_eq!(
        conn.query_row("SELECT count(*) FROM sync_log", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        before
    );
    // Imported Unicode items are searchable too.
    assert_eq!(
        media_items::search(&conn, "Ünïcødé")
            .unwrap()
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["med-music-1"]
    );
}

#[test]
fn restoring_an_item_logs_an_update_and_puts_it_back_in_search_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let id = media_items::add(&mut conn, &album(), 1_800_000_000_000).unwrap();
    let found = |conn: &Connection| media_items::search_ids(conn, "homogenic").unwrap();
    assert!(
        !media_items::restore(&mut conn, &id, 1_800_000_000_050).unwrap(),
        "a live item has nothing to restore"
    );
    assert!(media_items::soft_delete(&mut conn, &id, 1_800_000_000_100).unwrap());
    assert!(found(&conn).is_empty());
    assert!(media_items::restore(&mut conn, &id, 1_800_000_000_200).unwrap());
    assert_eq!(found(&conn), [id.as_str()], "found once, not twice");
    assert!(media_items::list(&conn).unwrap().iter().any(|r| r.id == id));
    // MyMediaScanner logs a restore as an update with the whole row, so other devices bring it back.
    let entries = log(&conn, &id);
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.1.as_str(), e.2))
            .collect::<Vec<_>>(),
        [
            ("insert", 1_800_000_000_000),
            ("delete", 1_800_000_000_100),
            ("update", 1_800_000_000_200)
        ]
    );
    let last: serde_json::Value = serde_json::from_str(&entries[2].3).unwrap();
    assert_eq!(
        (&last["deleted"], &last["updated_at"], &last["title"]),
        (
            &serde_json::json!(0),
            &serde_json::json!(1_800_000_000_200_i64),
            &serde_json::json!("Homogenic")
        )
    );
    assert!(media_items::soft_delete(&mut conn, &id, 1_800_000_000_300).unwrap());
    assert!(found(&conn).is_empty(), "deleting it again leaves no trace");
    assert!(!media_items::restore(&mut conn, "no-such-item", 1).unwrap());
    assert_eq!(log(&conn, &id).len(), 4);
    assert!(log(&conn, "no-such-item").is_empty());
}

#[test]
fn the_trash_lists_deleted_items_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let ids: Vec<String> = (0..3)
        .map(|n| media_items::add(&mut conn, &album(), 1_000 + n).unwrap())
        .collect();
    // A wishlist item is listed too, as in MyMediaScanner.
    conn.execute(
        "UPDATE media_items SET ownership_status = 'wishlist' WHERE id = ?1",
        [&ids[2]],
    )
    .unwrap();
    assert!(media_items::trash(&conn).unwrap().is_empty());
    media_items::soft_delete(&mut conn, &ids[2], 2_000).unwrap();
    media_items::soft_delete(&mut conn, &ids[0], 3_000).unwrap();
    assert_eq!(
        media_items::trash(&conn)
            .unwrap()
            .iter()
            .map(|r| (r.id.clone(), r.updated_at))
            .collect::<Vec<_>>(),
        [(ids[0].clone(), 3_000), (ids[2].clone(), 2_000)]
    );
}

#[test]
fn a_change_and_its_log_entry_commit_together_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    // Make the log write fail after the item write has run.
    conn.execute_batch("CREATE TRIGGER fail_log BEFORE INSERT ON sync_log BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;").unwrap();
    assert!(media_items::add(&mut conn, &album(), 1).is_err());
    assert_eq!(
        conn.query_row("SELECT count(*) FROM media_items", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn the_worker_serialises_calls_and_closes_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    let db = std::sync::Arc::new(Database::open(&path).unwrap());
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let db = db.clone();
            std::thread::spawn(move || {
                db.call(move |conn| {
                    media_items::add(
                        conn,
                        &NewMediaItem {
                            title: format!("Item {i}"),
                            ..album()
                        },
                        1_800_000_000_000 + i,
                    )
                    .unwrap()
                })
            })
        })
        .collect();
    let ids: std::collections::BTreeSet<String> =
        threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(db.call(|conn| media_items::list(conn).unwrap().len()), 8);
    drop(std::sync::Arc::into_inner(db).unwrap());
    // Closed: the file is consistent and opens again.
    let conn = scanner_storage::open(&path).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM sync_log", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        8
    );
    assert!(!Path::new(&format!("{}-journal", path.display())).exists());
}

#[test]
fn the_worker_refuses_a_flutter_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flutter.sqlite");
    std::fs::copy(SNAPSHOT_26, &path).unwrap();
    assert!(Database::open(&path).is_err());
}

#[test]
fn closing_the_worker_reports_that_the_file_is_released() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    let db = Database::open(&path).unwrap();
    db.call(|conn| media_items::add(conn, &album(), 1).unwrap());
    db.close().unwrap();
    // Closed means a single, complete file: no journal left behind, and it can be renamed and reopened.
    assert!(!Path::new(&format!("{}-journal", path.display())).exists());
    let moved = dir.path().join("moved.sqlite");
    std::fs::rename(&path, &moved).unwrap();
    assert_eq!(
        media_items::list(&scanner_storage::open(&moved).unwrap())
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn summaries_are_the_owned_live_items_read_for_the_collection_view() {
    use scanner_domain::catalogue::MediaType;
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    conn.execute(
        "UPDATE media_items SET year = 70000 WHERE id = 'med-game-1'",
        [],
    )
    .unwrap();
    // MyMediaScanner reads an unknown ownership status as owned (`DATA_MODEL.md`).
    conn.execute(
        "UPDATE media_items SET ownership_status = 'Wishlist' WHERE id = 'med-book-1'",
        [],
    )
    .unwrap();
    // Genres as MyMediaScanner's `_parseStringList` reads them: the strings of an array, else none.
    conn.execute_batch(
        r#"UPDATE media_items SET genres = '["Rock", 3, null, "Pop", "Rock"]' WHERE id = 'med-game-1';
           UPDATE media_items SET genres = '{"genre": "Jazz"}' WHERE id = 'med-book-1';
           UPDATE media_items SET genres = 'not json' WHERE id = 'med-dvd-legacy';
           UPDATE media_items SET cover_url = 'https://covers.example/1.jpg' WHERE id = 'med-game-1';
           UPDATE media_items SET cover_url = '' WHERE id = 'med-book-1';"#,
    )
    .unwrap();
    let items = media_items::summaries(&conn).unwrap();
    let cover = |id: &str| {
        let item = items.iter().find(|item| item.id == id).unwrap();
        item.cover_url.as_deref()
    };
    assert_eq!(cover("med-game-1"), Some("https://covers.example/1.jpg"));
    assert_eq!(cover("med-book-1"), None, "an empty address is no cover");
    assert_eq!(cover("med-dvd-legacy"), None);
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids.len(), 6, "the fixture's 6 owned live items: {ids:?}");
    assert!(
        !ids.contains(&"med-film-2"),
        "the soft-deleted item is not shown"
    );
    assert!(
        !ids.contains(&"med-tv-1"),
        "the wishlist item is not in the collection, as in MyMediaScanner"
    );
    assert!(
        ids.contains(&"med-book-1"),
        "an unknown ownership status reads as owned"
    );
    let by_id = |id: &str| items.iter().find(|i| i.id == id).unwrap();
    let film = by_id("med-film-1");
    assert_eq!(
        (
            film.title.as_str(),
            film.creator.as_str(),
            film.media_type,
            film.year,
            film.format.as_str(),
            film.barcode.as_str()
        ),
        (
            "Fixture Film 千と千尋 Café",
            "Synthetic fixture",
            MediaType::Film,
            Some(2001),
            "Blu-ray",
            "5012345678900"
        )
    );
    assert_eq!(
        by_id("med-dvd-legacy").media_type,
        MediaType::Unknown,
        "legacy `dvd` reads as Unknown"
    );
    assert_eq!(
        (film.date_added, film.user_rating),
        (1_765_000_000_000, Some(4.5)),
        "the date added (Unix milliseconds) and the rating, for MyMediaScanner's sorts"
    );
    let genres = |id: &str| by_id(id).genres.clone();
    assert_eq!(genres("med-film-1"), ["Animation", "Fantasy"]);
    assert_eq!(
        genres("med-game-1"),
        ["Rock", "Pop", "Rock"],
        "strings only, as stored"
    );
    assert!(genres("med-book-1").is_empty(), "not an array");
    assert!(
        genres("med-dvd-legacy").is_empty(),
        "invalid JSON reads as none (MyMediaScanner's decode would throw)"
    );
    assert_eq!(by_id("med-music-1").user_rating, None);
    let book = by_id("med-book-1");
    assert_eq!(
        (book.creator.as_str(), book.year, book.format.as_str()),
        ("", None, ""),
        "nulls read as empty"
    );
    assert_eq!(
        by_id("med-game-1").year,
        None,
        "a year that doesn't fit is not shown"
    );
}

#[test]
fn search_ids_follow_mymediascanners_full_text_search() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    // Neither first by title nor the newest, so only rank puts it first.
    conn.execute(
        "UPDATE media_items SET description = 'fixture fixture fixture' WHERE id = 'med-game-1'",
        [],
    )
    .unwrap();
    let ids = |text: &str| media_items::search_ids(&conn, text).unwrap();
    let all = ids("Fixture");
    assert_eq!(
        all.first().map(String::as_str),
        Some("med-game-1"),
        "by rank: {all:?}"
    );
    assert_eq!(
        all.len(),
        7,
        "every live item, the wishlist one too: {all:?}"
    );
    assert!(
        !all.iter().any(|id| id == "med-film-2"),
        "never a deleted item"
    );
    assert_eq!(
        ids("fixture nand"),
        ["med-book-1"],
        "the last word is a prefix; accents fold"
    );
    assert!(
        ids("fix album").is_empty(),
        "only the last word is a prefix"
    );
    assert!(
        ids("nicod").is_empty(),
        "words match from their start, not inside"
    );
    assert_eq!(
        ids("Novel — Ñandú"),
        ["med-book-1"],
        "a word with no letters is ignored"
    );
    assert!(
        ids("5012345678900").is_empty(),
        "the barcode isn't indexed, as in MyMediaScanner"
    );
    assert!(ids("   ").is_empty());
    assert_eq!(
        ids("\"quoted\" Ünïcødé"),
        Vec::<String>::new(),
        "quotes can't form syntax"
    );
}

/// Whether the full-text index holds exactly what a freshly filled index of the live rows would:
/// every word at every position (`fts5vocab` instance tables), and one size row per live item.
fn index_matches_live_rows(conn: &Connection) -> bool {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.fresh;
         DROP TABLE IF EXISTS temp.fresh_words;
         DROP TABLE IF EXISTS temp.live_words;
         CREATE VIRTUAL TABLE temp.fresh USING fts5(title, subtitle, description, publisher, genres);
         INSERT INTO temp.fresh(rowid, title, subtitle, description, publisher, genres)
           SELECT rowid, title, subtitle, description, publisher, genres FROM media_items WHERE deleted = 0;
         CREATE VIRTUAL TABLE temp.fresh_words USING fts5vocab(temp, fresh, instance);
         CREATE VIRTUAL TABLE temp.live_words USING fts5vocab(main, media_items_fts, instance);",
    )
    .unwrap();
    let differences: i64 = conn
        .query_row(
            "SELECT (SELECT count(*) FROM (SELECT * FROM temp.fresh_words EXCEPT SELECT * FROM temp.live_words))
                  + (SELECT count(*) FROM (SELECT * FROM temp.live_words EXCEPT SELECT * FROM temp.fresh_words))",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let sizes: i64 = conn
        .query_row("SELECT count(*) FROM media_items_fts_docsize", [], |r| {
            r.get(0)
        })
        .unwrap();
    let live: i64 = conn
        .query_row(
            "SELECT count(*) FROM media_items WHERE deleted = 0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    differences == 0 && sizes == live
}

/// Ranked, as MyMediaScanner searches: a missing size row makes this fail as "malformed".
fn ranked(conn: &Connection, word: &str) -> Vec<String> {
    conn.prepare(
        "SELECT m.id FROM media_items_fts f JOIN media_items m ON m.rowid = f.rowid
         WHERE media_items_fts MATCH ?1 AND m.deleted = 0 ORDER BY f.rank, m.rowid",
    )
    .unwrap()
    .query_map([format!("\"{word}\"")], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn edits_keep_every_live_item_in_full_text_search() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&imported(dir.path())).unwrap();
    assert!(
        index_matches_live_rows(&conn),
        "the import fills the index correctly"
    );
    // Found in Phase 2: MyMediaScanner's two update triggers fire newest first, so the new text was
    // indexed before the old was removed, and the removal took the shared words and the size row.
    media_items::rename(
        &mut conn,
        "med-music-1",
        "Fixture Album Ünïcødé (Deluxe)",
        1,
    )
    .unwrap();
    conn.execute(
        "UPDATE media_items SET updated_at = updated_at WHERE id = 'med-book-1'",
        [],
    )
    .unwrap();
    media_items::soft_delete(&mut conn, "med-game-1", 2).unwrap();
    assert!(
        index_matches_live_rows(&conn),
        "after a rename, a no-op update and a soft delete"
    );
    assert_eq!(
        ranked(&conn, "Ünïcødé"),
        ["med-music-1"],
        "a word the old title shared"
    );
    assert_eq!(
        ranked(&conn, "Ñandú"),
        ["med-book-1"],
        "an item updated without a text change"
    );
    assert!(!ranked(&conn, "Fixture").contains(&"med-game-1".to_owned()));
    conn.execute(
        "UPDATE media_items SET deleted = 0 WHERE id = 'med-game-1'",
        [],
    )
    .unwrap();
    assert!(index_matches_live_rows(&conn), "after a restore");
    assert!(ranked(&conn, "Fixture").contains(&"med-game-1".to_owned()));
    // An item that was already deleted when it was imported has never been in the index.
    assert!(media_items::restore(&mut conn, "med-film-2", 3).unwrap());
    assert!(
        index_matches_live_rows(&conn),
        "after its first restore here"
    );
    assert_eq!(ranked(&conn, "Sequel"), ["med-film-2"]);
    assert!(media_items::soft_delete(&mut conn, "med-film-2", 4).unwrap());
    assert!(
        index_matches_live_rows(&conn),
        "and after deleting it again"
    );
    assert!(ranked(&conn, "Sequel").is_empty());
}

#[test]
fn a_library_damaged_by_the_old_triggers_is_repaired_when_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = imported(dir.path());
    damaged_schema_1(&path);
    let conn = scanner_storage::open(&path).unwrap();
    assert!(index_matches_live_rows(&conn), "opening applies the repair");
    assert_eq!(ranked(&conn, "Ünïcødé"), ["med-music-1"]);
}

#[test]
fn a_schema_1_backup_is_repaired_when_it_is_restored() {
    let tmp = tempfile::tempdir().unwrap();
    let backup = imported(tmp.path());
    damaged_schema_1(&backup);
    let dir = scanner_storage::DataDir::new(tmp.path().join("data"));
    dir.open().unwrap().close().unwrap();
    let staged = dir.stage_restore(&backup, "restore").unwrap();
    dir.activate(&staged, None).unwrap();
    let db = dir.open().unwrap();
    let (repaired, found) =
        db.call(|conn| (index_matches_live_rows(conn), ranked(conn, "Ünïcødé")));
    db.close().unwrap();
    assert!(repaired, "the restored library is repaired as it opens");
    assert_eq!(found, ["med-music-1"]);
}

/// Turns a library back into Rust schema 1, MyMediaScanner's triggers in its order included, and
/// edits one item with them, which damages the full-text index as schema 1 did.
fn damaged_schema_1(path: &Path) {
    {
        let conn = scanner_storage::open(path).unwrap();
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS media_items_fts_update;
             DROP TRIGGER IF EXISTS media_items_fts_update_insert;
             CREATE TRIGGER media_items_fts_update
               AFTER UPDATE ON media_items WHEN old.deleted = 0 BEGIN
                 INSERT INTO media_items_fts(media_items_fts, rowid, title, subtitle, description, publisher, genres)
                 VALUES ('delete', old.rowid, old.title, old.subtitle, old.description, old.publisher, old.genres);
               END;
             CREATE TRIGGER media_items_fts_update_insert
               AFTER UPDATE ON media_items WHEN new.deleted = 0 BEGIN
                 INSERT INTO media_items_fts(rowid, title, subtitle, description, publisher, genres)
                 VALUES (new.rowid, new.title, new.subtitle, new.description, new.publisher, new.genres);
               END;
             UPDATE media_items SET updated_at = updated_at WHERE id = 'med-music-1';
             DELETE FROM schema_migrations WHERE version > 1;
             PRAGMA user_version = 1;",
        )
        .unwrap();
        assert!(
            !index_matches_live_rows(&conn),
            "the old triggers damage the index"
        );
        assert!(ranked(&conn, "Ünïcødé").is_empty());
    }
}

#[test]
fn a_damaged_mymediascanner_index_is_not_carried_into_the_import() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &source).unwrap();
    {
        // An edit in MyMediaScanner, made through its own triggers, on this copy only.
        let flutter = Connection::open(&source).unwrap();
        flutter
            .execute(
                "UPDATE media_items SET updated_at = updated_at WHERE id = 'med-music-1'",
                [],
            )
            .unwrap();
        assert!(
            !index_matches_live_rows(&flutter),
            "MyMediaScanner's index is damaged"
        );
    }
    let staging = import_snapshot(&source, &dir.path().join("migration"))
        .unwrap()
        .staging;
    {
        // Read only, before anything opens it: the importer's own index, not the repair's.
        let staged =
            Connection::open_with_flags(&staging, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        assert!(
            index_matches_live_rows(&staged),
            "the import builds its own index"
        );
    }
    let conn = scanner_storage::open(&staging).unwrap();
    assert_eq!(ranked(&conn, "Ünïcødé"), ["med-music-1"]);
}

#[test]
fn errors_are_written_to_the_log_without_what_they_quote() {
    use scanner_storage::{Failpoint, StorageError};
    let tmp = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&tmp.path().join("library.sqlite")).unwrap();
    // SQLite quotes the text it could not read, here as it would a search.
    let quoted: StorageError = conn
        .query_row(
            "SELECT count(*) FROM media_items_fts WHERE media_items_fts MATCH ?1",
            ["marker:text"],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_err()
        .into();
    assert!(quoted.to_string().contains("marker"), "{quoted}");
    assert_eq!(quoted.for_log(), "SQLite error 1 (SQL logic error)");
    // A value that can't be read: rusqlite's message may hold it.
    let value: StorageError = conn
        .query_row("SELECT 'marker'", [], |r| r.get::<_, i64>(0))
        .unwrap_err()
        .into();
    assert_eq!(
        value.for_log(),
        "SQLite: a value or statement wasn't accepted"
    );
    // A statement that can't be prepared: rusqlite's message holds the whole statement.
    let statement: StorageError = conn
        .prepare("SELECT marker FROM marker")
        .unwrap_err()
        .into();
    assert!(statement.to_string().contains("marker"));
    assert_eq!(statement.for_log(), "SQLite error 1 (SQL logic error)");

    let path = || std::path::PathBuf::from("/Users/marker/library.sqlite");
    for (error, expected) in [
        (
            StorageError::Worker("marker".into()),
            "the database worker failed",
        ),
        (
            StorageError::InvalidBackup("marker".into()),
            "not a usable backup",
        ),
        (StorageError::Exists(path()), "the file already exists"),
        (
            StorageError::ReadOnly(path()),
            "the folder can't be written",
        ),
        (
            StorageError::Activation("marker".into()),
            "activation refused",
        ),
        (
            StorageError::InvalidSettings("marker".into()),
            "the settings file can't be read",
        ),
        (
            StorageError::Io(std::io::Error::other("marker")),
            "input/output error: other error",
        ),
        (
            StorageError::Io(std::io::ErrorKind::PermissionDenied.into()),
            "input/output error: permission denied",
        ),
        // These say nothing about the user's data, so the log has the whole message.
        (
            StorageError::NewerSchema {
                found: 9,
                supported: 2,
            },
            "the database uses schema 9, newer than this build supports (2)",
        ),
        (
            StorageError::Interrupted(Failpoint::AfterJournal),
            "activation stopped at AfterJournal (test failpoint)",
        ),
    ] {
        assert_eq!(error.for_log(), expected);
    }
}

/// Every column of an item as SQLite holds it, so that a test sees any column that changed.
fn columns(
    conn: &Connection,
    id: &str,
) -> std::collections::BTreeMap<String, rusqlite::types::Value> {
    let mut statement = conn
        .prepare("SELECT * FROM media_items WHERE id = ?1")
        .unwrap();
    let names: Vec<String> = statement.column_names().map(Into::into).collect();
    statement
        .query_row([id], |r| {
            names
                .iter()
                .enumerate()
                .map(|(ix, name)| Ok((name.clone(), r.get(ix)?)))
                .collect()
        })
        .unwrap()
}

fn changed(conn: &Connection, id: &str, change: impl FnOnce()) -> Vec<String> {
    let before = columns(conn, id);
    change();
    let after = columns(conn, id);
    before
        .into_iter()
        .filter(|(name, value)| after[name] != *value)
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn an_edit_writes_only_what_changed_and_logs_the_full_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = imported(dir.path());
    let conn = scanner_storage::open(&path).unwrap();
    let mut writer = scanner_storage::open(&path).unwrap();

    // A type MyMediaScanner doesn't know stays as it is stored; MyMediaScanner would save "unknown".
    let id = "med-dvd-legacy";
    let before = media_items::metadata(&conn, id).unwrap().unwrap();
    assert_eq!(before.media_type, "dvd");
    let after = ItemMetadata {
        title: "Renamed".into(),
        ..before.clone()
    };
    let logged = log(&conn, id).len();
    let names = changed(&conn, id, || {
        assert!(media_items::edit(&mut writer, id, &before, &after, 1_900_000_000_000).unwrap());
    });
    assert_eq!(names, ["title", "updated_at"]);
    assert_eq!(media_items::metadata(&conn, id).unwrap().unwrap(), after);
    let entries = log(&conn, id);
    assert_eq!(entries.len(), logged + 1);
    let (entity, operation, at, payload) = entries.last().unwrap();
    assert_eq!(
        (entity.as_str(), operation.as_str(), *at),
        ("media_item", "update", 1_900_000_000_000)
    );
    let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
    assert_eq!(payload["title"], "Renamed");
    assert_eq!(payload["media_type"], "dvd");
    assert_eq!(media_items::search_ids(&conn, "renamed").unwrap(), [id]);

    // Every field, then every field emptied: emptied ones become NULL, as in MyMediaScanner.
    let id = "med-film-1";
    let before = media_items::metadata(&conn, id).unwrap().unwrap();
    let full = ItemMetadata {
        media_type: "tv".into(),
        title: "T".into(),
        subtitle: Some("S".into()),
        description: Some("line 1\nline 2".into()),
        year: Some(-5),
        publisher: Some("P".into()),
        format: Some("DVD".into()),
        resolution: Some("576p".into()),
        review: Some("R\n\nR".into()),
    };
    let names = changed(&conn, id, || {
        assert!(media_items::edit(&mut writer, id, &before, &full, 2).unwrap());
    });
    assert_eq!(
        names,
        [
            "description",
            "extra_metadata",
            "format",
            "media_type",
            "publisher",
            "subtitle",
            "title",
            "updated_at",
            "user_review",
            "year",
        ]
    );
    assert_eq!(media_items::metadata(&conn, id).unwrap().unwrap(), full);
    let empty = ItemMetadata {
        media_type: "tv".into(),
        title: "T".into(),
        ..Default::default()
    };
    assert!(media_items::edit(&mut writer, id, &full, &empty, 3).unwrap());
    assert_eq!(media_items::metadata(&conn, id).unwrap().unwrap(), empty);
    for column in [
        "subtitle",
        "description",
        "year",
        "publisher",
        "format",
        "user_review",
    ] {
        assert_eq!(
            columns(&conn, id)[column],
            rusqlite::types::Value::Null,
            "{column}"
        );
    }
}

#[test]
fn a_resolution_leaves_the_rest_of_the_extra_metadata_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let id = media_items::add(&mut conn, &album(), 1).unwrap();
    let extra = |conn: &Connection| -> String {
        conn.query_row("SELECT extra_metadata FROM media_items", [], |r| r.get(0))
            .unwrap()
    };
    // Keys out of order, a decimal that a float would shorten, and text outside ASCII.
    let original = r#"{"tmdb_id":7,"a":{"z":1.0,"b":[1,"é"]},"long":12345678901234567890}"#;
    conn.execute("UPDATE media_items SET extra_metadata = ?1", [original])
        .unwrap();
    let before = media_items::metadata(&conn, &id).unwrap().unwrap();
    let chosen = ItemMetadata {
        resolution: Some("1080p".into()),
        ..before.clone()
    };
    media_items::edit(&mut conn, &id, &before, &chosen, 2).unwrap();
    assert_eq!(
        extra(&conn),
        original.replace("67890}", r#"67890,"resolution":"1080p"}"#)
    );
    media_items::edit(&mut conn, &id, &chosen, &before, 3).unwrap();
    assert_eq!(extra(&conn), original);

    // Anything that isn't an object with text there has no resolution, and can still be edited.
    for odd in ["[1]", "not json", r#"{"resolution":1080}"#] {
        conn.execute("UPDATE media_items SET extra_metadata = ?1", [odd])
            .unwrap();
        let before = media_items::metadata(&conn, &id).unwrap().unwrap();
        assert_eq!(before.resolution, None, "{odd}");
        let after = ItemMetadata {
            title: format!("with {odd}"),
            ..before.clone()
        };
        assert!(media_items::edit(&mut conn, &id, &before, &after, 4).unwrap());
        assert_eq!(extra(&conn), odd);
    }
}

#[test]
fn an_edit_of_a_missing_or_deleted_item_or_with_no_change_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let id = media_items::add(&mut conn, &album(), 1).unwrap();
    let before = media_items::metadata(&conn, &id).unwrap().unwrap();
    assert!(media_items::edit(&mut conn, &id, &before, &before, 2).unwrap());
    assert_eq!(log(&conn, &id).len(), 1, "nothing changed, nothing logged");
    let after = ItemMetadata {
        year: Some(1998),
        ..before.clone()
    };
    media_items::soft_delete(&mut conn, &id, 3).unwrap();
    assert!(!media_items::edit(&mut conn, &id, &before, &after, 4).unwrap());
    assert_eq!(log(&conn, &id).len(), 2);
    assert_eq!(media_items::metadata(&conn, &id).unwrap(), None);
    assert_eq!(media_items::metadata(&conn, "no-such-item").unwrap(), None);
}

#[test]
fn an_item_added_by_hand_is_stored_as_mymediascanner_stores_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let metadata = ItemMetadata {
        media_type: "film".into(),
        title: "Solaris".into(),
        description: Some("A station.".into()),
        year: Some(1972),
        format: Some("DVD".into()),
        resolution: Some("576p".into()),
        review: Some("Slow.".into()),
        ..Default::default()
    };
    let id = media_items::add_by_hand(&mut conn, &metadata, 5).unwrap();
    let row = columns(&conn, &id);
    let text = |name: &str| match &row[name] {
        rusqlite::types::Value::Text(text) => text.clone(),
        other => panic!("{name}: {other:?}"),
    };
    let barcode = text("barcode");
    let uuid = barcode.strip_prefix("MANUAL-").unwrap();
    assert_eq!((uuid.len(), &uuid[14..15]), (36, "7"));
    assert_ne!(uuid, id, "its own UUID");
    assert_eq!(text("barcode_type"), "MANUAL");
    assert_eq!(text("ownership_status"), "owned");
    assert_eq!(text("extra_metadata"), r#"{"resolution":"576p"}"#);
    assert_eq!(text("genres"), "[]");
    // An owned item enters the collection now (`SaveMediaItemUseCase`).
    for column in ["date_added", "date_scanned", "updated_at", "acquired_at"] {
        assert_eq!(row[column], rusqlite::types::Value::Integer(5), "{column}");
    }
    assert_eq!(row["subtitle"], rusqlite::types::Value::Null);
    assert_eq!(
        media_items::metadata(&conn, &id).unwrap().unwrap(),
        metadata
    );
    let entries = log(&conn, &id);
    assert_eq!(entries.len(), 1, "one insert");
    assert_eq!(entries[0].1, "insert");
    assert!(entries[0].3.contains("576p"));
}

#[test]
fn a_rating_is_the_only_change_and_logs_the_full_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = imported(dir.path());
    let conn = scanner_storage::open(&path).unwrap();
    let mut writer = scanner_storage::open(&path).unwrap();
    let id = "med-film-1";
    let logged = log(&conn, id).len();
    for (now, rating, stored) in [
        (
            1_900_000_000_000,
            Some(3.0),
            rusqlite::types::Value::Real(3.0),
        ),
        (1_900_000_000_001, None, rusqlite::types::Value::Null),
    ] {
        let names = changed(&conn, id, || {
            assert!(media_items::rate(&mut writer, id, rating, now).unwrap());
        });
        assert_eq!(names, ["updated_at", "user_rating"]);
        assert_eq!(columns(&conn, id)["user_rating"], stored);
    }
    let entries = log(&conn, id);
    assert_eq!(entries.len(), logged + 2);
    assert_eq!(entries[logged].1, "update");
    let payload: serde_json::Value = serde_json::from_str(&entries[logged].3).unwrap();
    assert_eq!(payload["user_rating"], 3.0);
    assert_eq!(payload["user_review"], "Synthetic review.");

    // Deleted or missing: nothing written, nothing logged.
    assert!(!media_items::rate(&mut writer, "med-film-2", Some(1.0), 5).unwrap());
    assert!(!media_items::rate(&mut writer, "no-such-item", Some(1.0), 5).unwrap());
    assert!(log(&conn, "no-such-item").is_empty());
}

#[test]
fn details_read_as_mymediascanners_metadata_section() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let details = |id: &str| media_items::details(&conn, id).unwrap().unwrap();
    let rows = |id: &str| {
        let rows = details(id).rows.into_iter();
        rows.map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
    };

    let film = details("med-film-1");
    assert_eq!(film.rating, Some(4.5));
    assert_eq!(film.review.as_deref(), Some("Synthetic review."));
    assert_eq!(film.critic.as_deref(), Some("87.0/100 fixture"));
    assert_eq!(
        film.description.as_deref(),
        Some("A synthetic film record with Unicode text.")
    );
    assert_eq!(film.sources, ["tmdb"]);
    assert_eq!(
        rows("med-film-1"),
        [
            "Format: Blu-ray",
            "Publisher: Fixture Pictures",
            "Year: 2001",
            "Barcode: 5012345678900 (ean13)",
            "Genres: Animation, Fantasy",
        ]
    );
    // Only the barcode is always there.
    let game = details("med-game-1");
    assert_eq!((game.rating, game.review, game.critic), (None, None, None));
    assert_eq!(rows("med-game-1").len(), 1);

    let set = |id: &str, sql: &str| {
        conn.execute(&format!("UPDATE media_items SET {sql} WHERE id = ?1"), [id])
            .unwrap();
    };
    // Empty text reads as nothing, a year is shown as stored, and a score keeps its scale.
    set(
        "med-game-1",
        "format = '', user_review = '', description = '', year = 70000, critic_score = 8.25, critic_source = NULL",
    );
    let game = details("med-game-1");
    assert_eq!((game.review, game.description), (None, None));
    assert_eq!(game.critic.as_deref(), Some("8.3/10"));
    assert_eq!(rows("med-game-1")[0], "Year: 70000");

    // The fields for each type, with the values of MyMediaScanner's own tests.
    for (media_type, extra, expected) in [
        (
            "film",
            r#"{"director":"Ridley Scott","runtime_minutes":117}"#,
            "Director: Ridley Scott|Runtime: 117 min",
        ),
        ("TV", r#"{"runtime_minutes":"45"}"#, "Runtime: 45 min"),
        (
            "music",
            r#"{"artists":["Daft Punk","Pharrell Williams"],"label":"Columbia"}"#,
            "Artist: Daft Punk, Pharrell Williams|Label: Columbia",
        ),
        (
            "book",
            r#"{"authors":["Terry Pratchett","Neil Gaiman"],"page_count":412,"isbn13":"9780552137034","isbn10":"0552137030"}"#,
            "Author: Terry Pratchett, Neil Gaiman|Pages: 412|ISBN: 9780552137034",
        ),
        (
            "book",
            r#"{"isbn10":"0552137030","isbn13":null,"authors":[]}"#,
            "ISBN: 0552137030",
        ),
        ("game", r#"{"director":"Nobody"}"#, ""),
        ("dvd", r#"{"director":"Nobody"}"#, ""),
        // MyMediaScanner's panel fails on these; here the field is left out.
        (
            "film",
            r#"{"director":["A","B"],"runtime_minutes":null}"#,
            "",
        ),
        ("music", r#"{"artists":"One","label":3}"#, ""),
        ("film", "[1]", ""),
        ("film", "not json", ""),
    ] {
        conn.execute(
            "UPDATE media_items SET media_type = ?1, extra_metadata = ?2 WHERE id = 'med-tv-1'",
            [media_type, extra],
        )
        .unwrap();
        assert_eq!(
            rows("med-tv-1")[1..].join("|"),
            expected,
            "{media_type} {extra}"
        );
    }

    assert_eq!(
        media_items::details(&conn, "med-film-2").unwrap(),
        None,
        "deleted"
    );
    assert_eq!(media_items::details(&conn, "no-such-item").unwrap(), None);
}

#[test]
fn details_have_what_an_item_belongs_to() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let organised = |id: &str| media_items::details(&conn, id).unwrap().unwrap().organised;

    // Without the tag that was taken off, though its row is still there.
    let film = organised("med-film-1");
    assert_eq!(film.tags, ["favourite ⭐"]);
    assert_eq!(film.shelves, ["Fixture Shelf ✨"]);
    assert_eq!(
        film.location,
        Some(vec![
            "Fixture Living Room 🛋".to_string(),
            "Fixture Shelf A".into()
        ])
    );
    let series = film.series.unwrap();
    assert_eq!(
        (series.name.as_str(), series.position, series.total),
        ("Fixture Saga", Some(1), Some(3))
    );
    assert_eq!(film.condition.as_deref(), Some("nearMint"));
    assert_eq!(
        (film.price_paid, film.current_value),
        (Some(12.5), Some(15.0))
    );
    assert_eq!(film.retailer.as_deref(), Some("Fixture Shop"));
    assert_eq!(film.acquired_at, Some(1_762_408_000_000));
    assert_eq!(film.current_value_as_of, Some(1_764_913_600_000));
    assert_eq!(film.loans.len(), 1);
    let loan = &film.loans[0];
    assert_eq!(loan.borrower.as_deref(), Some("Fixture Borrower"));
    assert_eq!(
        (loan.lent_at, loan.due_at, loan.returned_at),
        (1_765_000_000_000, Some(1_766_209_600_000), None)
    );

    // Taken off its shelf, half read, and brought back.
    let book = organised("med-book-1");
    assert!(book.shelves.is_empty());
    assert_eq!(
        (book.progress_current, book.progress_total),
        (Some(120), Some(300))
    );
    assert_eq!(book.progress_unit.as_deref(), Some("page"));
    assert!(book.started_at.is_some() && book.completed_at.is_none());
    assert_eq!(book.loans[0].borrower.as_deref(), Some("Zoë Ñandú"));
    assert!(book.loans[0].returned_at.is_some());

    // Nothing at all.
    assert_eq!(organised("med-film-3"), Default::default());
}

#[test]
fn details_leave_out_what_is_deleted_and_say_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&imported(dir.path())).unwrap();
    let organised = || {
        media_items::details(&conn, "med-film-1")
            .unwrap()
            .unwrap()
            .organised
    };
    let run = |sql: &str| conn.execute_batch(sql).unwrap();

    // Several are in the order that MyMediaScanner's lists have them.
    run("INSERT INTO media_item_tags VALUES ('med-film-1', 'tag-old', 1, 0);
         INSERT INTO tags (id, name, updated_at) VALUES ('tag-b', 'Gift', 1);
         INSERT INTO media_item_tags VALUES ('med-film-1', 'tag-b', 1, 0);
         INSERT INTO shelf_items VALUES ('shelf-old', 'med-film-1', 0, 1, 0);
         INSERT INTO shelves (id, name, sort_order, updated_at) VALUES ('shelf-0', 'Zed', -1, 1);
         INSERT INTO shelf_items VALUES ('shelf-0', 'med-film-1', 0, 1, 0);
         INSERT INTO loans (id, media_item_id, borrower_id, lent_at, updated_at, deleted)
             VALUES ('loan-gone', 'med-film-1', 'bor-1', 9, 9, 1);
         INSERT INTO loans (id, media_item_id, borrower_id, lent_at, returned_at, updated_at)
             VALUES ('loan-later', 'med-film-1', 'no-such-borrower', 1766000000000, 1766000000001, 9);");
    let film = organised();
    assert_eq!(film.tags, ["favourite ⭐", "Gift"], "a deleted tag is gone");
    assert_eq!(film.shelves, ["Zed", "Fixture Shelf ✨"]);
    let borrowers: Vec<_> = film.loans.iter().map(|l| l.borrower.as_deref()).collect();
    assert_eq!(
        borrowers,
        [None, Some("Fixture Borrower")],
        "the latest first"
    );

    // A deleted borrower or location is still named. A deleted series isn't.
    run(
        "UPDATE borrowers SET deleted = 1; UPDATE locations SET deleted = 1; UPDATE series SET deleted = 1;",
    );
    let film = organised();
    assert_eq!(film.loans[1].borrower.as_deref(), Some("Fixture Borrower"));
    assert_eq!(film.location.unwrap(), ["Fixture Shelf A"], "its own only");
    assert_eq!(film.series, None);

    // A circle ends, and a location that isn't there is an empty path.
    run(
        "UPDATE locations SET deleted = 0, parent_id = iif(id = 'loc-root', 'loc-shelf', 'loc-root')",
    );
    assert_eq!(organised().location.unwrap().len(), 2);
    run("UPDATE media_items SET location_id = 'no-such-place' WHERE id = 'med-film-1'");
    assert_eq!(organised().location, Some(Vec::new()));
}

#[test]
fn a_barcode_finds_every_live_item_that_has_it_however_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let mut add = |title: &str, barcode: &str| {
        let item = NewMediaItem {
            barcode: barcode.into(),
            title: title.into(),
            year: Some(1998),
            ..album()
        };
        media_items::add(&mut conn, &item, 1).unwrap()
    };
    add("B, as stored", "012345678905");
    add("A, from another program", "0-12345-67890-5");
    let wanted = add("C, wanted", "012345678905");
    let deleted = add("D, deleted", "012345678905");
    add("E, another", "5012345678900");
    add("F, without one", "");
    media_items::soft_delete(&mut conn, &deleted, 2).unwrap();
    conn.execute(
        "UPDATE media_items SET ownership_status = 'wishlist' WHERE id = ?1",
        [&wanted],
    )
    .unwrap();
    let found = media_items::with_barcode(&conn, "12345678905").unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|item| (item.title.as_str(), item.wishlist))
        .collect();
    assert_eq!(
        found,
        [
            ("A, from another program", false),
            ("B, as stored", false),
            ("C, wanted", true)
        ]
    );
    let other = media_items::with_barcode(&conn, "5012345678900").unwrap();
    assert_eq!(
        (other[0].media_type.as_str(), other[0].year),
        ("music", Some(1998))
    );
    assert!(media_items::with_barcode(&conn, "").unwrap().is_empty());
}

#[test]
fn a_scanned_item_keeps_its_barcode_and_mymediascanners_name_for_its_type() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let metadata = ItemMetadata {
        media_type: "music".into(),
        title: "Vespertine".into(),
        format: Some("CD".into()),
        ..Default::default()
    };
    let id = media_items::add_scanned(&mut conn, &metadata, "12345678905", None, false, 5).unwrap();
    let row = columns(&conn, &id);
    let text = |name: &str| rusqlite::types::Value::Text(name.into());
    assert_eq!(row["barcode"], text("012345678905"));
    assert_eq!(row["barcode_type"], text("upcA"));
    assert_eq!(row["ownership_status"], text("owned"));
    assert_eq!(
        media_items::metadata(&conn, &id).unwrap().unwrap(),
        metadata
    );
    assert_eq!(log(&conn, &id).len(), 1);
}

fn looked_up() -> (ItemMetadata, Found) {
    let form = ItemMetadata {
        media_type: "music".into(),
        title: "As the user wrote it".into(),
        subtitle: Some("Björk".into()),
        year: Some(2001),
        ..Default::default()
    };
    let found = Found {
        sources: vec![scanner_domain::lookup::Source::MusicBrainz.name().into()],
        description: None,
        critic_score: None,
        critic_source: None,
        media_type: scanner_domain::catalogue::MediaType::Music,
        title: Some("As it was found".into()),
        subtitle: None,
        year: None,
        publisher: None,
        format: None,
        genres: vec!["Electronic".into(), "Trip \"hop\" ü".into()],
        cover_url: Some("https://example.com/front.jpg".into()),
        series_id: Some("mb:rg-1".into()),
        series_name: Some("Vespertine".into()),
        extra_metadata: r#"{"z":1,"a":[null,"ü"],"musicbrainz_release_id":"r-1"}"#.into(),
    };
    (form, found)
}

#[test]
fn a_critics_score_is_saved_with_every_service_that_was_asked() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let (form, mut found) = looked_up();
    found.sources = vec!["discogs".into(), "audiodb".into()];
    found.critic_score = Some(8.5);
    found.critic_source = Some("TheAudioDB".into());
    let id = media_items::add_scanned(&mut conn, &form, "4006381333931", Some(&found), false, 5)
        .unwrap();
    let row = columns(&conn, &id);
    let text = |text: &str| rusqlite::types::Value::Text(text.into());
    assert_eq!(row["source_apis"], text(r#"["discogs","audiodb"]"#));
    assert_eq!(row["critic_score"], rusqlite::types::Value::Real(8.5));
    assert_eq!(row["critic_source"], text("TheAudioDB"));
}

#[test]
fn a_looked_up_item_is_saved_with_what_the_form_does_not_show() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let (form, found) = looked_up();
    let id = media_items::add_scanned(&mut conn, &form, "4006381333931", Some(&found), false, 5)
        .unwrap();
    let row = columns(&conn, &id);
    let text = |text: &str| rusqlite::types::Value::Text(text.into());
    // What the user left in the form counts, not what was found.
    assert_eq!(row["title"], text("As the user wrote it"));
    assert_eq!(row["subtitle"], text("Björk"));
    assert_eq!(row["cover_url"], text("https://example.com/front.jpg"));
    assert_eq!(row["genres"], text(r#"["Electronic","Trip \"hop\" ü"]"#));
    assert_eq!(row["source_apis"], text(r#"["musicbrainz"]"#));
    assert_eq!(
        row["extra_metadata"],
        text(&found.extra_metadata),
        "as it came"
    );
    assert_eq!(row["ownership_status"], text("owned"));
    assert_eq!(row["acquired_at"], rusqlite::types::Value::Integer(5));
    let series: (String, String, String, String, String, i64) = conn
        .query_row(
            "SELECT id, external_id, name, media_type, source, updated_at FROM series",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(row["series_id"], text(&series.0));
    let (external, name) = ("mb:rg-1".to_string(), "Vespertine".to_string());
    let expected = (external, name, "music".into(), "mb".into(), 5);
    assert_eq!((series.1, series.2, series.3, series.4, series.5), expected);
    // One entry each, and the item's already has its series.
    let logged = log(&conn, &id);
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].1, "insert");
    assert!(
        logged[0]
            .3
            .contains(&format!(r#""series_id":"{}""#, series.0))
    );
    let logged = log(&conn, &series.0);
    assert_eq!((logged.len(), logged[0].1.as_str()), (1, "insert"));
}

#[test]
fn a_resolution_is_added_to_what_was_found() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let (mut form, found) = looked_up();
    form.resolution = Some("1080p".into());
    let id = media_items::add_scanned(&mut conn, &form, "4006381333931", Some(&found), false, 5)
        .unwrap();
    let extra = r#"{"z":1,"a":[null,"ü"],"musicbrainz_release_id":"r-1","resolution":"1080p"}"#;
    let rusqlite::types::Value::Text(stored) = &columns(&conn, &id)["extra_metadata"] else {
        panic!("it is text");
    };
    assert_eq!(stored, extra);
}

#[test]
fn a_wishlist_item_is_not_acquired() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let (form, _) = looked_up();
    let id = media_items::add_scanned(&mut conn, &form, "4006381333931", None, true, 5).unwrap();
    let row = columns(&conn, &id);
    assert_eq!(
        row["ownership_status"],
        rusqlite::types::Value::Text("wishlist".into())
    );
    assert_eq!(row["acquired_at"], rusqlite::types::Value::Null);
    assert_eq!(row["series_id"], rusqlite::types::Value::Null);
    assert_eq!(
        row["extra_metadata"],
        rusqlite::types::Value::Text("{}".into())
    );
    assert!(media_items::with_barcode(&conn, "4006381333931").unwrap()[0].wishlist);
}

#[test]
fn a_series_is_found_again_brought_back_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let (form, mut found) = looked_up();
    let add = |conn: &mut Connection, found: &Found, now| {
        media_items::add_scanned(conn, &form, "4006381333931", Some(found), false, now).unwrap()
    };
    let first = add(&mut conn, &found, 5);
    let series = columns(&conn, &first)["series_id"].clone();
    let rusqlite::types::Value::Text(id) = series.clone() else {
        panic!("it has a series");
    };
    // The same again changes nothing, so it logs nothing either.
    let second = add(&mut conn, &found, 6);
    assert_eq!(columns(&conn, &second)["series_id"], series);
    assert_eq!(log(&conn, &id).len(), 1);
    // The service has renamed it.
    found.series_name = Some("Vespertine (2001)".into());
    add(&mut conn, &found, 7);
    assert_eq!(log(&conn, &id).last().unwrap().1, "update");
    // MyMediaScanner can't save into one that was deleted: the ID it wants is taken.
    conn.execute_batch("UPDATE series SET deleted = 1, total_count = 3")
        .unwrap();
    let fourth = add(&mut conn, &found, 8);
    assert_eq!(columns(&conn, &fourth)["series_id"], series);
    let row: (String, i64, i64, i64) = conn
        .query_row(
            "SELECT name, total_count, updated_at, deleted FROM series",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(row, ("Vespertine (2001)".into(), 3, 8, 0));
    assert_eq!(log(&conn, &id).len(), 3);
}

#[test]
fn an_item_that_cannot_be_saved_leaves_no_series_behind() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON media_items BEGIN SELECT RAISE(ABORT, 'no'); END",
    )
    .unwrap();
    let (form, found) = looked_up();
    media_items::add_scanned(&mut conn, &form, "4006381333931", Some(&found), false, 5)
        .unwrap_err();
    let left: i64 = conn
        .query_row(
            "SELECT (SELECT count(*) FROM series) + (SELECT count(*) FROM sync_log)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn the_same_title_and_year_is_found_whatever_its_case() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let mut add = |title: &str, year, wishlist| {
        let form = ItemMetadata {
            media_type: "music".into(),
            title: title.into(),
            year,
            ..Default::default()
        };
        media_items::add_scanned(&mut conn, &form, "4006381333931", None, wishlist, 5).unwrap()
    };
    add("Ágætis byrjun", Some(1999), false);
    add("ÁGÆTIS BYRJUN", Some(1999), true);
    add("Ágætis byrjun", Some(2000), false);
    add("Ágætis byrjun", None, false);
    let gone = add("ágætis byrjun", Some(1999), false);
    media_items::soft_delete(&mut conn, &gone, 6).unwrap();
    let found = |title: &str, year| media_items::with_title(&conn, title, year).unwrap();
    // MyMediaScanner's search can't match a capital Á: SQLite's lower() only knows A to Z.
    let same = found("ágætis BYRJUN", Some(1999));
    let titles: Vec<_> = same
        .iter()
        .map(|item| (item.title.as_str(), item.wishlist))
        .collect();
    assert_eq!(titles, [("ÁGÆTIS BYRJUN", true), ("Ágætis byrjun", false)]);
    assert_eq!(
        found("ágætis byrjun", None).len(),
        1,
        "no year is only like no year"
    );
    assert_eq!(found("ágætis", Some(1999)).len(), 0);
}
