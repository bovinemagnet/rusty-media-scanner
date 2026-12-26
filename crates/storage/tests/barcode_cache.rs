use scanner_domain::lookup::Source;
use scanner_storage::barcode_cache::{self, Kept};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn kept(json: &str) -> Option<Kept> {
    Some(Kept {
        source: "musicbrainz".into(),
        json: json.into(),
    })
}

#[test]
fn an_answer_is_kept_for_seven_days_under_mymediascanners_key() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    let now = 100 * DAY;
    let read = |barcode, at| barcode_cache::kept(&conn, barcode, at).unwrap();
    assert_eq!(read("012345678905", now), None);
    barcode_cache::keep(
        &conn,
        "0-12345-67890-5",
        Source::MusicBrainz,
        "{\"a\":1}",
        now,
    )
    .unwrap();
    assert_eq!(read("12345678905", now + 7 * DAY), kept("{\"a\":1}"));
    assert_eq!(read("012345678905", now + 7 * DAY + 1), None, "too old");
    // Kept by a clock that was wrong: it would never grow old.
    assert_eq!(read("012345678905", now - 1), None);
    // The newer answer takes its place.
    barcode_cache::keep(
        &conn,
        "012345678905",
        Source::MusicBrainz,
        "{\"a\":2}",
        now + 1,
    )
    .unwrap();
    assert_eq!(read("012345678905", now + 1), kept("{\"a\":2}"));
    let row: (String, String, String, i64, i64) = conn
        .query_row(
            "SELECT barcode, media_type_hint, source_api, cached_at, count(*) FROM barcode_cache",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "012345678905".into(),
            "music".into(),
            "musicbrainz".into(),
            now + 1,
            1
        )
    );
    barcode_cache::forget(&conn, "12345678905").unwrap();
    assert_eq!(read("012345678905", now + 1), None);
    let logged: i64 = conn
        .query_row("SELECT count(*) FROM sync_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(logged, 0, "never synced, as in MyMediaScanner");
}

#[test]
fn a_shops_answer_has_no_kind_as_in_mymediascanner() {
    let dir = tempfile::tempdir().unwrap();
    let conn = scanner_storage::open(&dir.path().join("library.sqlite")).unwrap();
    barcode_cache::keep(&conn, "4006381333931", Source::Upcitemdb, "{}", 1).unwrap();
    let row: (Option<String>, String) = conn
        .query_row(
            "SELECT media_type_hint, source_api FROM barcode_cache",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(row, (None, "upcitemdb".into()));
}
