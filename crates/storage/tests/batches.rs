//! The batch and its rows, as MyMediaScanner's `BatchSessionDao` and `batch_item_mapper.dart` write them.

use rusqlite::Connection;
use scanner_domain::batch::{Item, Queue, Status};
use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{Answer, Candidate, Found, Source};
use scanner_storage::batches::{self, Saving};

fn library() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    (dir, conn)
}

fn found() -> Found {
    Found {
        sources: vec!["musicbrainz".into()],
        media_type: MediaType::Music,
        title: Some("Homogenic".into()),
        subtitle: Some("Björk".into()),
        description: Some("A \"fourth\" album".into()),
        year: Some(1997),
        publisher: Some("One Little Indian".into()),
        format: Some("CD".into()),
        genres: vec!["Electronic".into()],
        cover_url: Some("https://example.com/a.jpg".into()),
        series_id: None,
        series_name: None,
        critic_score: Some(9.0),
        critic_source: Some("Somebody".into()),
        extra_metadata: r#"{"z":1,"a":[null,"ü"]}"#.into(),
    }
}

/// What `_metadataResultToMap` makes of [`found`], worked out from its source.
const METADATA: &str = r#"{"barcode":"5016958020224","barcodeType":"ean13","mediaType":"music","title":"Homogenic","subtitle":"Björk","description":"A \"fourth\" album","coverUrl":"https://example.com/a.jpg","year":1997,"publisher":"One Little Indian","format":"CD","genres":["Electronic"],"extraMetadata":{"z":1,"a":[null,"ü"]},"sourceApis":["musicbrainz"],"criticScore":9.0,"criticSource":"Somebody"}"#;

fn text(conn: &Connection, sql: &str) -> String {
    conn.query_row(sql, [], |row| row.get::<_, Option<String>>(0))
        .unwrap()
        .unwrap_or("NULL".into())
}

const ORDER: &str = "SELECT group_concat(barcode || ':' || sort_order, ' ') FROM
    (SELECT * FROM batch_queue_items ORDER BY sort_order)";

#[test]
fn a_scan_is_not_found_until_somebody_answers() {
    let item = batches::scanned("0-12345-67890-5", false, 7);
    assert_eq!(item.barcode, "012345678905");
    assert_eq!(item.barcode_type, "upcA");
    assert_eq!((item.scanned_at, item.status), (7, Status::NotFound));
    assert_eq!(item.metadata, None);
    assert_eq!(
        item.result.as_deref(),
        Some(r#"{"type":"notFound","barcode":"012345678905","barcodeType":"upcA"}"#)
    );
    assert_ne!(item.id, batches::scanned("012345678905", false, 7).id);
    assert_eq!(batches::scanned("1", true, 7).status, Status::Duplicate);
}

#[test]
fn an_answer_is_written_as_mymediascanner_writes_it() {
    let item = batches::scanned("5016958020224", false, 1);
    let one = Answer::One(Box::new(found()));
    let one = batches::answered(&item, Source::MusicBrainz, &one);
    assert_eq!(one.status, Status::Confirmed);
    assert_eq!(one.metadata.as_deref(), Some(METADATA));
    assert_eq!(
        one.result.as_deref(),
        Some(&*format!(
            r#"{{"type":"single","metadata":{METADATA},"isDuplicate":false}}"#
        ))
    );
    assert_eq!(batches::found(&one), Some(found()), "nothing is lost");
    assert_eq!((one.id, one.scanned_at), (item.id.clone(), 1));
    let nothing = batches::answered(&item, Source::MusicBrainz, &Answer::Nothing);
    assert_eq!(nothing, item);
}

#[test]
fn a_series_comes_after_mymediascanners_own_keys() {
    let item = batches::scanned("5016958020224", false, 1);
    let mut found = found();
    found.series_id = Some("mb:g".into());
    found.series_name = Some("Homogenic".into());
    let item = batches::chosen(&item, &found);
    let own = METADATA.strip_suffix('}').unwrap();
    assert_eq!(
        item.metadata.as_deref(),
        Some(&*format!(
            r#"{own},"seriesExternalId":"mb:g","seriesName":"Homogenic"}}"#
        ))
    );
    assert_eq!(batches::found(&item), Some(found));
}

#[test]
fn several_are_kept_to_choose_from_with_what_tells_them_apart() {
    let item = batches::scanned("5016958020224", false, 1);
    let first = Candidate {
        source_id: "a".into(),
        title: "Homogenic".into(),
        subtitle: Some("Björk".into()),
        year: Some(1997),
        format: Some("CD".into()),
        country: Some("GB".into()),
        label: Some("A Label".into()),
        catalogue_number: Some("TPLP 71".into()),
        ..Default::default()
    };
    let second = Candidate {
        source_id: "b".into(),
        title: "Other".into(),
        ..Default::default()
    };
    let several = Answer::Several(vec![first.clone(), second.clone()]);
    let item = batches::answered(&item, Source::MusicBrainz, &several);
    assert_eq!((item.status, &item.metadata), (Status::Conflict, &None));
    assert_eq!(
        item.result.as_deref(),
        Some(concat!(
            r#"{"type":"multiMatch","barcode":"5016958020224","barcodeType":"ean13","candidates":["#,
            r#"{"sourceApi":"musicbrainz","sourceId":"a","title":"Homogenic","subtitle":"Björk","coverUrl":null,"year":1997,"format":"CD","mediaType":"music","country":"GB","label":"A Label","catalogueNumber":"TPLP 71"},"#,
            r#"{"sourceApi":"musicbrainz","sourceId":"b","title":"Other","subtitle":null,"coverUrl":null,"year":null,"format":null,"mediaType":"music"}]}"#
        ))
    );
    assert_eq!(
        batches::offered(&item),
        Some(("musicbrainz".into(), vec![first, second]))
    );
    // The others stay on offer after one is chosen, as in MyMediaScanner.
    let chosen = batches::chosen(&item, &found());
    assert_eq!(chosen.status, Status::Confirmed);
    assert_eq!(chosen.metadata.as_deref(), Some(METADATA));
    assert_eq!(chosen.result, item.result);
}

#[test]
fn a_duplicate_that_is_kept_goes_on_where_it_was() {
    let scan = batches::scanned("5016958020224", true, 1);
    assert_eq!(
        batches::kept(&scan).status,
        Status::NotFound,
        "nobody was asked"
    );
    let as_duplicate = |answer| {
        let mut item = batches::answered(&scan, Source::MusicBrainz, &answer);
        item.status = Status::Duplicate;
        batches::kept(&item).status
    };
    assert_eq!(
        as_duplicate(Answer::One(Box::new(found()))),
        Status::Confirmed
    );
    let several = vec![Candidate::default(), Candidate::default()];
    assert_eq!(as_duplicate(Answer::Several(several)), Status::Conflict);
}

#[test]
fn the_batch_is_there_after_a_restart_in_its_order() {
    let (dir, mut conn) = library();
    batches::store(&mut conn, &[], 1).unwrap();
    assert_eq!(
        text(&conn, "SELECT CAST(count(*) AS TEXT) FROM batch_sessions"),
        "0"
    );

    let mut queue = Queue::default();
    for (ix, barcode) in ["1", "2", "3"].into_iter().enumerate() {
        queue.add(batches::scanned(barcode, false, ix as i64));
        batches::store(&mut conn, queue.items(), 10).unwrap();
    }
    assert_eq!(text(&conn, ORDER), "1:0 2:1 3:2");
    let second = queue.items()[1].id.clone();
    queue.remove(&second);
    batches::store(&mut conn, queue.items(), 11).unwrap();
    assert_eq!(text(&conn, ORDER), "1:0 3:1");
    let session = "SELECT status || ' ' || item_count || ' ' || created_at || ' ' ||
        coalesce(completed_at, '-') FROM batch_sessions";
    assert_eq!(text(&conn, session), "active 2 10 -");
    queue.undo();
    batches::store(&mut conn, queue.items(), 12).unwrap();
    // MyMediaScanner gives the one that came back the number of the one after it.
    assert_eq!(text(&conn, ORDER), "1:0 2:1 3:2");
    drop(conn);

    let conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    assert_eq!(batches::waiting(&conn).unwrap(), queue.items());
    assert_eq!(
        text(&conn, "SELECT CAST(count(*) AS TEXT) FROM batch_sessions"),
        "1"
    );
    assert_eq!(
        text(&conn, "SELECT CAST(count(*) AS TEXT) FROM sync_log"),
        "0",
        "never synced, as in MyMediaScanner"
    );
}

#[test]
fn an_answer_is_there_after_a_restart() {
    let (_dir, mut conn) = library();
    let item = batches::scanned("5016958020224", false, 1);
    batches::store(&mut conn, std::slice::from_ref(&item), 1).unwrap();
    let one = Answer::One(Box::new(found()));
    let item = batches::answered(&item, Source::MusicBrainz, &one);
    batches::store(&mut conn, std::slice::from_ref(&item), 2).unwrap();
    assert_eq!(batches::waiting(&conn).unwrap(), [item]);
}

/// MyMediaScanner's rows: two active batches, one of them empty, and one that is done.
fn imported(conn: &Connection) {
    conn.execute_batch(
        r#"INSERT INTO batch_sessions VALUES ('done', 1, 2, 'completed', 1), ('old', 3, NULL, 'active', 3), ('empty', 9, NULL, 'active', 0);
        INSERT INTO batch_queue_items VALUES
        ('x', 'done', '9', 'ean13', 'saved', 1, NULL, NULL, 0),
        ('c', 'old', '3', 'EAN-13', 'of a later version', 3, NULL, NULL, 2),
        ('a', 'old', '1', 'upca', 'confirmed', 1, '{"title":"Kept","mediaType":"film","year":2001,"genres":null,"later":[1, 2],"sourceApis":["discogs","audiodb"]}', NULL, 0),
        ('b', 'old', '2', 'EAN-13', 'conflict', 2, NULL, '{"type":"multiMatch","barcode":"2","barcodeType":"EAN-13","candidates":[{"sourceApi":"discogs","sourceId":"123","title":"Option A","subtitle":null,"coverUrl":"u","year":2020,"format":null,"mediaType":"music"}]}', 1);"#,
    )
    .unwrap();
}

const ROWS: &str =
    "SELECT group_concat(quote(id) || quote(session_id) || quote(barcode_type) || quote(status)
    || quote(scanned_at) || quote(metadata_json) || quote(scan_result_json), char(10))
    FROM (SELECT * FROM batch_queue_items WHERE id != 'b' ORDER BY id)";

#[test]
fn an_imported_batch_is_read_and_only_what_changes_is_written() {
    let (_dir, mut conn) = library();
    imported(&conn);
    let mut queue = Queue::new(batches::waiting(&conn).unwrap());
    let ids: Vec<_> = queue.items().iter().map(|item| &*item.id).collect();
    assert_eq!(ids, ["a", "b", "c"], "the batch with something in it");
    let first = batches::found(&queue.items()[0]).unwrap();
    assert_eq!(first.title.as_deref(), Some("Kept"));
    assert_eq!(
        (first.media_type, first.year),
        (MediaType::Film, Some(2001))
    );
    assert_eq!(first.sources, ["discogs", "audiodb"]);
    assert_eq!((first.genres, &*first.extra_metadata), (vec![], "{}"));
    let (source, offered) = batches::offered(&queue.items()[1]).unwrap();
    assert_eq!(
        (&*source, &*offered[0].source_id, offered[0].year),
        ("discogs", "123", Some(2020))
    );
    assert_eq!(queue.items()[2].status, Status::NotFound);

    let before = text(&conn, ROWS);
    queue.remove("b");
    batches::store(&mut conn, queue.items(), 20).unwrap();
    assert_eq!(text(&conn, ROWS), before, "the others are as they were");
    assert_eq!(
        text(
            &conn,
            "SELECT group_concat(item_count) FROM (SELECT * FROM batch_sessions ORDER BY id)"
        ),
        "1,0,2"
    );
    assert_eq!(
        text(
            &conn,
            "SELECT CAST(sort_order AS TEXT) FROM batch_queue_items WHERE id = 'c'"
        ),
        "1"
    );
    queue.undo();
    batches::store(&mut conn, queue.items(), 21).unwrap();
    assert_eq!(batches::waiting(&conn).unwrap(), queue.items());
}

#[test]
fn json_that_cannot_be_read_is_nothing_and_stays() {
    let item = Item {
        metadata: Some("damaged".into()),
        result: Some(r#"{"type":"of a later version"}"#.into()),
        ..batches::scanned("1", false, 1)
    };
    assert_eq!(batches::found(&item), None);
    assert_eq!(batches::offered(&item), None);
    let (_dir, mut conn) = library();
    batches::store(&mut conn, std::slice::from_ref(&item), 1).unwrap();
    assert_eq!(batches::waiting(&conn).unwrap(), [item]);

    // `extra_metadata` is always an object.
    let item = Item {
        metadata: Some(r#"{"title":"A","extraMetadata":[1]}"#.into()),
        ..batches::scanned("1", false, 1)
    };
    assert_eq!(batches::found(&item).unwrap().extra_metadata, "{}");
}

#[test]
fn a_confirmed_item_without_details_is_not_found() {
    let (_dir, conn) = library();
    conn.execute_batch(
        "INSERT INTO batch_sessions VALUES ('s', 1, NULL, 'active', 1);
         INSERT INTO batch_queue_items VALUES ('a', 's', '1', 'ean13', 'confirmed', 1, NULL, NULL, 0)",
    )
    .unwrap();
    assert_eq!(batches::waiting(&conn).unwrap()[0].status, Status::NotFound);
}

#[test]
fn a_batch_that_cannot_be_stored_is_left_as_it_was() {
    let (_dir, mut conn) = library();
    let first = batches::scanned("1", false, 1);
    batches::store(&mut conn, std::slice::from_ref(&first), 1).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER no_second BEFORE INSERT ON batch_queue_items WHEN new.barcode = '2'
         BEGIN SELECT raise(ABORT, 'no'); END",
    )
    .unwrap();
    let other = batches::scanned("2", false, 2);
    assert!(batches::store(&mut conn, &[other], 2).is_err());
    assert_eq!(batches::waiting(&conn).unwrap(), [first]);
}

/// A batch of items that are ready to be saved, one for each barcode.
fn ready(conn: &mut Connection, barcodes: &[&str]) -> Vec<Item> {
    let items: Vec<_> = barcodes
        .iter()
        .map(|barcode| {
            let mut found = found();
            found.title = Some(format!("Title of {barcode}"));
            batches::chosen(&batches::scanned(barcode, false, 1), &found)
        })
        .collect();
    batches::store(conn, &items, 1).unwrap();
    items
}

/// The barcode and ownership of what is in the library, and how much of it was logged.
fn owned(conn: &Connection) -> String {
    let items = "SELECT group_concat(barcode || ' ' || ownership_status, ', ') FROM
        (SELECT * FROM media_items ORDER BY rowid)";
    let logged = "SELECT CAST(count(*) AS TEXT) FROM sync_log WHERE entity_type = 'media_item'";
    format!("{}; {} logged", text(conn, items), text(conn, logged))
}

const STATUSES: &str = "SELECT group_concat(barcode || ' ' || status, ', ') FROM
    (SELECT * FROM batch_queue_items ORDER BY sort_order)";

#[test]
fn an_item_is_saved_once_with_all_that_was_found() {
    let (_dir, mut conn) = library();
    let mut full = found();
    (full.series_id, full.series_name) = (Some("mb:g".into()), Some("Homogenic".into()));
    let item = batches::chosen(&batches::scanned("5016958020224", false, 1), &full);
    batches::store(&mut conn, std::slice::from_ref(&item), 1).unwrap();
    let Saving::Saved(id) = batches::save(&mut conn, &item.id, false, false, 9).unwrap() else {
        panic!("it wasn't saved");
    };
    let row: Vec<Option<String>> = conn
        .query_row(
            "SELECT media_items.id, barcode, barcode_type, media_items.media_type, title, subtitle, description, CAST(year AS TEXT),
             publisher, format, genres, cover_url, extra_metadata, source_apis, CAST(critic_score AS TEXT), critic_source,
             ownership_status, CAST(acquired_at AS TEXT), series.name
             FROM media_items JOIN series ON series.id = series_id",
            [],
            |row| (0..19).map(|ix| row.get(ix)).collect(),
        )
        .unwrap();
    let row: Vec<_> = row.iter().map(|text| text.as_deref().unwrap()).collect();
    assert_eq!(
        row,
        [
            &*id,
            "5016958020224",
            "ean13",
            "music",
            "Homogenic",
            "Björk",
            "A \"fourth\" album",
            "1997",
            "One Little Indian",
            "CD",
            r#"["Electronic"]"#,
            "https://example.com/a.jpg",
            r#"{"z":1,"a":[null,"ü"]}"#,
            r#"["musicbrainz"]"#,
            "9.0",
            "Somebody",
            "owned",
            "9",
            "Homogenic"
        ]
    );
    assert_eq!(text(&conn, STATUSES), "5016958020224 saved");
    assert_eq!(
        batches::save(&mut conn, &item.id, true, false, 10).unwrap(),
        Saving::WasSaved
    );
    assert_eq!(owned(&conn), "5016958020224 owned; 1 logged");
}

#[test]
fn an_older_batch_that_is_stored_late_does_not_take_a_save_back() {
    let (dir, mut conn) = library();
    let items = ready(&mut conn, &["1", "2"]);
    batches::save(&mut conn, &items[0].id, false, false, 2).unwrap();
    batches::store(&mut conn, &items, 3).unwrap();
    assert_eq!(text(&conn, STATUSES), "1 saved, 2 confirmed");
    // Not even one that doesn't have it at all.
    batches::store(&mut conn, &items[1..], 4).unwrap();
    assert!(text(&conn, STATUSES).contains("1 saved"));
    assert_eq!(
        text(&conn, "SELECT CAST(item_count AS TEXT) FROM batch_sessions"),
        "2"
    );
    drop(conn);
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    assert_eq!(
        batches::save(&mut conn, &items[0].id, false, false, 5).unwrap(),
        Saving::WasSaved
    );
    assert_eq!(owned(&conn), "1 owned; 1 logged");
}

#[test]
fn an_item_that_cannot_be_saved_leaves_nothing_and_can_be_saved_later() {
    let (dir, mut conn) = library();
    let items = ready(&mut conn, &["1", "2", "3"]);
    for (no, on) in [
        ("item", "INSERT ON media_items WHEN new.barcode = '2'"),
        (
            "log",
            "INSERT ON sync_log WHEN (SELECT barcode FROM media_items WHERE id = new.entity_id) = '2'",
        ),
        ("mark", "UPDATE ON batch_queue_items WHEN new.barcode = '2'"),
    ] {
        conn.execute_batch(&format!(
            "CREATE TRIGGER no BEFORE {on} BEGIN SELECT raise(ABORT, 'no'); END"
        ))
        .unwrap();
        batches::save(&mut conn, &items[0].id, false, false, 2).unwrap();
        assert!(
            batches::save(&mut conn, &items[1].id, false, false, 2).is_err(),
            "{no}"
        );
        conn.execute_batch("DROP TRIGGER no").unwrap();
        assert_eq!(owned(&conn), "1 owned; 1 logged", "{no}");
        assert_eq!(
            text(&conn, STATUSES),
            "1 saved, 2 confirmed, 3 confirmed",
            "{no}"
        );
    }
    drop(conn);
    let mut conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    for item in batches::waiting(&conn).unwrap() {
        batches::save(&mut conn, &item.id, false, true, 3).unwrap();
    }
    assert_eq!(owned(&conn), "1 owned, 2 wishlist, 3 wishlist; 3 logged");
}

#[test]
fn what_the_library_has_by_now_is_saved_only_if_it_is_wanted_anyway() {
    let (_dir, mut conn) = library();
    let items = ready(&mut conn, &["1", "2"]);
    // The first by its barcode, the second by its title and year.
    conn.execute_batch(
        "INSERT INTO media_items (id, barcode, barcode_type, media_type, title, year, date_added, date_scanned, updated_at, ownership_status)
         VALUES ('m1', '01', '', 'music', 'Another', 1, 1, 1, 1, 'wishlist'), ('m2', '77', '', 'music', 'TITLE of 2', 1997, 1, 1, 1, 'owned')",
    )
    .unwrap();
    for item in &items {
        assert_eq!(
            batches::save(&mut conn, &item.id, false, false, 2).unwrap(),
            Saving::There
        );
        assert_eq!(
            batches::save(&mut conn, &item.id, false, false, 2).unwrap(),
            Saving::NotReady
        );
    }
    assert_eq!(text(&conn, STATUSES), "1 duplicate, 2 duplicate");
    let kept: Vec<_> = batches::waiting(&conn)
        .unwrap()
        .iter()
        .map(batches::kept)
        .collect();
    batches::store(&mut conn, &kept, 3).unwrap();
    for item in &items {
        let saved = batches::save(&mut conn, &item.id, true, false, 4).unwrap();
        assert!(matches!(saved, Saving::Saved(_)));
    }
    assert_eq!(text(&conn, STATUSES), "1 saved, 2 saved");
}

#[test]
fn the_second_of_two_with_one_title_and_year_waits_to_be_kept() {
    let (_dir, mut conn) = library();
    // Two editions, say: both are called Homogenic, of 1997.
    let items = ["1", "2"].map(|barcode| {
        let scanned = batches::scanned(barcode, false, 1);
        batches::chosen(&scanned, &found())
    });
    batches::store(&mut conn, &items, 1).unwrap();
    let mut save =
        |ix: usize, anyway| batches::save(&mut conn, &items[ix].id, anyway, false, 2).unwrap();
    assert!(matches!(save(0, false), Saving::Saved(_)));
    assert_eq!(save(1, false), Saving::There);
}

#[test]
fn an_imported_item_is_saved_as_mymediascanner_would() {
    let (_dir, mut conn) = library();
    imported(&conn);
    conn.execute_batch(
        "UPDATE batch_queue_items SET metadata_json = '{\"mediaType\":\"film\"}' WHERE id = 'a'",
    )
    .unwrap();
    assert!(matches!(
        batches::save(&mut conn, "a", false, false, 2).unwrap(),
        Saving::Saved(_)
    ));
    let saved = "SELECT barcode || ' ' || barcode_type || ' ' || title || ' ' || media_type FROM media_items";
    assert_eq!(text(&conn, saved), "1 upca Unknown film");
    for not_ready in ["b", "c", "nowhere"] {
        assert_eq!(
            batches::save(&mut conn, not_ready, true, false, 2).unwrap(),
            Saving::NotReady
        );
    }
    assert_eq!(owned(&conn), "1 owned; 1 logged");
}

#[test]
fn a_batch_that_is_finished_goes_into_the_history() {
    let (_dir, mut conn) = library();
    batches::finish(&mut conn, 1).unwrap();
    assert!(batches::history(&conn, 20).unwrap().is_empty());
    let session = "SELECT group_concat(status || ' ' || coalesce(completed_at, '-') || ' ' || item_count, ', ')
        FROM (SELECT * FROM batch_sessions ORDER BY created_at)";
    // All of it saved.
    let first = ready(&mut conn, &["1"]);
    batches::save(&mut conn, &first[0].id, false, false, 2).unwrap();
    batches::finish(&mut conn, 5).unwrap();
    assert_eq!(text(&conn, session), "completed 5 1");
    assert!(batches::waiting(&conn).unwrap().is_empty());
    // Some of it, and then a new one.
    let second = ready(&mut conn, &["2", "3"]);
    conn.execute_batch("UPDATE batch_sessions SET created_at = 6 WHERE status = 'active'")
        .unwrap();
    batches::save(&mut conn, &second[0].id, false, false, 7).unwrap();
    batches::finish(&mut conn, 8).unwrap();
    ready(&mut conn, &["4"]);
    assert_eq!(batches::waiting(&conn).unwrap()[0].barcode, "4");

    let past = batches::history(&conn, 20).unwrap();
    let of = |past: &batches::Past| {
        let items = past.items.iter().map(|i| (i.barcode.clone(), i.status));
        (
            past.created_at,
            past.status.clone(),
            items.collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        past.iter().map(of).collect::<Vec<_>>(),
        [
            (
                6,
                "discarded".into(),
                vec![("2".into(), Status::Saved), ("3".into(), Status::Confirmed)]
            ),
            (1, "completed".into(), vec![("1".into(), Status::Saved)]),
        ]
    );
    assert_eq!(batches::history(&conn, 1).unwrap(), past[..1]);
}
