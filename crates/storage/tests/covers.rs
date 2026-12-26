//! The items without a cover, and the covers that are found for them.

use rusqlite::Connection;
use scanner_domain::lookup::Source;
use scanner_storage::media_items;

fn library() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    conn.execute_batch(
        r#"INSERT INTO media_items (id, barcode, barcode_type, media_type, title, subtitle, cover_url, extra_metadata, deleted, ownership_status, date_added, date_scanned, updated_at) VALUES
        ('music', '4006381333931', 'ean13', 'music', 'An Album', 'A Band', NULL, '{"musicbrainz_release_id":"r-1","musicbrainz_release_group_id":"g-1"}', 0, 'owned', 1, 1, 1),
        ('book', '9780141036137', 'isbn13', 'book', 'A Book', NULL, '', 'not JSON', 0, 'wishlist', 2, 1, 1),
        ('hand', 'MANUAL-1', 'MANUAL', 'music', 'By Hand', '', NULL, '{"musicbrainz_release_id":7}', 0, 'owned', 3, 1, 1),
        ('film', '5012345678900', 'ean13', 'film', 'A Film', NULL, NULL, '{}', 0, 'owned', 4, 1, 1),
        ('covered', '1', 'ean13', 'music', 'Covered', NULL, 'https://example.com/a.jpg', '{}', 0, 'owned', 5, 1, 1),
        ('gone', '2', 'ean13', 'music', 'Deleted', NULL, NULL, '{}', 1, 'owned', 6, 1, 1);"#,
    )
    .unwrap();
    (dir, conn)
}

#[test]
fn what_has_no_cover_and_a_service_knows_is_listed_with_what_it_is_asked_with() {
    let (_dir, conn) = library();
    let missing = media_items::without_cover(&conn).unwrap();
    assert_eq!(missing.others, 1, "the film");
    let ids: Vec<_> = missing.items.iter().map(|item| &*item.id).collect();
    assert_eq!(ids, ["hand", "book", "music"], "the newest first");
    let [hand, book, music] = &missing.items[..] else {
        unreachable!()
    };
    assert_eq!(
        (hand.source, &hand.barcode, &hand.creator),
        (Source::MusicBrainz, &None, &None)
    );
    assert_eq!(hand.release, None, "that is no ID");
    assert_eq!(book.barcode.as_deref(), Some("9780141036137"));
    assert_eq!(music.creator.as_deref(), Some("A Band"));
    assert_eq!(music.release.as_deref(), Some("r-1"));
    assert_eq!(music.release_group.as_deref(), Some("g-1"));
}

#[test]
fn a_cover_is_written_only_where_there_is_none() {
    let (_dir, mut conn) = library();
    let mut set = |id: &str| {
        media_items::set_missing_cover(&mut conn, id, "https://example.com/new.jpg", 9).unwrap()
    };
    assert!(set("music") && set("book"));
    assert!(!set("music") && !set("covered") && !set("gone") && !set("nowhere"));
    let all: String = conn
        .query_row(
            "SELECT group_concat(id || ' ' || coalesce(cover_url, '-') || ' ' || updated_at || ' ' ||
                (SELECT count(*) FROM sync_log WHERE entity_id = media_items.id AND operation = 'update'), ', ')
             FROM (SELECT * FROM media_items WHERE id != 'hand' AND id != 'film' ORDER BY date_added) AS media_items",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        all,
        "music https://example.com/new.jpg 9 1, book https://example.com/new.jpg 9 1, \
         covered https://example.com/a.jpg 1 0, gone - 1 0"
    );
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM sync_log WHERE entity_id = 'music'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(payload.contains("https://example.com/new.jpg"), "{payload}");
}
