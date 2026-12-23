use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, types::Value};
use scanner_storage::{
    ImportError, ImportOptions, SnapshotError, import_snapshot, import_snapshot_with,
};
use serde_json::Value as Json;

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";
const SNAPSHOT_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
const MANIFEST_26: &str = "../../tests/fixtures/flutter-schema-26-populated/manifest.json";

fn manifest() -> Json {
    serde_json::from_str(&std::fs::read_to_string(MANIFEST_26).unwrap()).unwrap()
}

/// A copy of the committed snapshot in its own directory; the fixture itself is never opened.
fn backup(dir: &Path) -> PathBuf {
    let path = dir.join("backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &path).unwrap();
    path
}

/// A copy of the schema-27 snapshot, written by MyMediaScanner's own repositories at schema 27
/// with the same generator and data as the schema-26 one.
fn backup_27(dir: &Path) -> PathBuf {
    let path = dir.join("backup27.sqlite");
    std::fs::copy(SNAPSHOT_27, &path).unwrap();
    path
}

fn key_clause(key: &serde_json::Map<String, Json>) -> (String, Vec<Value>) {
    let clause = key
        .keys()
        .map(|k| format!("\"{k}\" = ?"))
        .collect::<Vec<_>>()
        .join(" AND ");
    (
        clause,
        key.values()
            .map(|v| match v {
                Json::String(s) => Value::Text(s.clone()),
                Json::Number(n) => Value::Integer(n.as_i64().unwrap()),
                v => panic!("key {v}"),
            })
            .collect(),
    )
}

fn cell(conn: &Connection, entry: &Json) -> Value {
    let (clause, params) = key_clause(entry["key"].as_object().unwrap());
    let sql = format!(
        "SELECT \"{}\" FROM \"{}\" WHERE {clause}",
        entry["column"].as_str().unwrap(),
        entry["table"].as_str().unwrap()
    );
    conn.query_row(&sql, rusqlite::params_from_iter(params), |r| r.get(0))
        .unwrap()
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Every manifest fact, checked against the staging database.
fn assert_matches_manifest(staging: &Path) {
    let conn = Connection::open(staging).unwrap();
    let m = manifest();
    for (table, rows) in m["row_counts"].as_object().unwrap() {
        assert_eq!(
            count(&conn, &format!("SELECT count(*) FROM \"{table}\"")),
            rows.as_i64().unwrap(),
            "{table}"
        );
    }
    for e in m["exact_values"].as_array().unwrap() {
        let want = match &e["value"] {
            Json::String(s) => Value::Text(s.clone()),
            Json::Number(n) => Value::Integer(n.as_i64().unwrap()),
            v => panic!("{v}"),
        };
        assert_eq!(cell(&conn, e), want, "{e}");
    }
    for e in m["json_values"].as_array().unwrap() {
        let Value::Text(text) = cell(&conn, e) else {
            panic!("{e}: not text")
        };
        assert_eq!(
            serde_json::from_str::<Json>(&text).unwrap(),
            e["value"],
            "{e}"
        );
    }
    for e in m["is_null"].as_array().unwrap() {
        assert_eq!(cell(&conn, e), Value::Null, "{e}");
    }
    for e in m["not_null"].as_array().unwrap() {
        assert_ne!(cell(&conn, e), Value::Null, "{e}");
    }
    for (id, media_type) in m["media_types"].as_object().unwrap() {
        let got: String = conn
            .query_row(
                "SELECT media_type FROM media_items WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(got, media_type.as_str().unwrap());
    }
    for (table, ids) in m["soft_deleted"].as_object().unwrap() {
        for id in ids.as_array().unwrap() {
            let deleted: i64 = conn
                .query_row(
                    &format!("SELECT deleted FROM \"{table}\" WHERE id = ?1"),
                    [id.as_str().unwrap()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(deleted, 1, "{table} {id}");
        }
    }
    for (query, ids) in m["fts_matches"].as_object().unwrap() {
        let mut stmt = conn.prepare("SELECT m.id FROM media_items_fts f JOIN media_items m ON m.rowid = f.rowid WHERE media_items_fts MATCH ?1 ORDER BY m.id").unwrap();
        let got: Vec<String> = stmt
            .query_map([query], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let want: Vec<String> = ids
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(got, want, "FTS {query}");
    }
    // Soft-deleted items stay out of search, as Flutter's triggers keep them.
    let title: String = conn
        .query_row(
            "SELECT title FROM media_items WHERE id = 'med-film-2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let phrase = format!("\"{}\"", title.replace('"', "\"\""));
    assert_eq!(
        count(
            &conn,
            &format!(
                "SELECT count(*) FROM media_items_fts WHERE media_items_fts MATCH '{}'",
                phrase.replace('\'', "''")
            )
        ),
        0,
        "deleted item is searchable"
    );
    // The index holds exactly the live items (a plain count of the FTS table would read the content table).
    assert_eq!(
        count(&conn, "SELECT count(*) FROM media_items_fts_docsize"),
        count(&conn, "SELECT count(*) FROM media_items WHERE deleted = 0")
    );
}

#[test]
fn a_schema_26_backup_imports_value_for_value() {
    let dir = tempfile::tempdir().unwrap();
    let source = backup(dir.path());
    let before = std::fs::read(&source).unwrap();
    let report = import_snapshot(&source, &dir.path().join("migration")).unwrap();

    assert_eq!(report.snapshot.flutter_schema, 26);
    assert_eq!(report.staging, dir.path().join("migration/staging.sqlite"));
    assert_eq!(report.tables.len(), 19);
    assert!(
        report.relationship_warnings.is_empty(),
        "{:?}",
        report.relationship_warnings
    );
    for t in &report.tables {
        assert_eq!(
            Some(t.rows),
            report.snapshot.table(&t.name).map(|s| s.rows),
            "{}",
            t.name
        );
    }
    assert_matches_manifest(&report.staging);

    // The staging database is a Rust database, and pending sync work came across unchanged.
    let staging = scanner_storage::open(&report.staging).unwrap();
    let source_conn = Connection::open(&source).unwrap();
    assert_eq!(
        count(&staging, "SELECT count(*) FROM sync_log"),
        count(&source_conn, "SELECT count(*) FROM sync_log")
    );
    drop(source_conn);
    assert_eq!(
        std::fs::read(&source).unwrap(),
        before,
        "the backup must not change"
    );
    assert!(!dir.path().join("migration/staging.sqlite.partial").exists());

    // The report is kept beside the staging database.
    let saved: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("migration/import-report.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["flutter_schema"], 26);
    assert_eq!(saved["sha256"], report.snapshot.sha256);
    assert_eq!(saved["tables"]["media_items"], 8);
    assert!(saved["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn a_schema_27_backup_imports_the_same_data() {
    let dir = tempfile::tempdir().unwrap();
    let report = import_snapshot(&backup_27(dir.path()), &dir.path().join("migration")).unwrap();
    assert_eq!(report.snapshot.flutter_schema, 27);
    assert_matches_manifest(&report.staging);
}

#[test]
fn importing_the_same_backup_twice_gives_identical_databases() {
    let dir = tempfile::tempdir().unwrap();
    let source = backup(dir.path());
    let a = import_snapshot(&source, &dir.path().join("a")).unwrap();
    let b = import_snapshot(&source, &dir.path().join("b")).unwrap();
    assert_eq!(a.tables, b.tables);
    let conn = Connection::open(&a.staging).unwrap();
    conn.execute("ATTACH ?1 AS b", [b.staging.to_str().unwrap()])
        .unwrap();
    for t in &a.tables {
        let n = &t.name;
        assert_eq!(
            count(
                &conn,
                &format!(
                    "SELECT count(*) FROM (SELECT * FROM main.\"{n}\" EXCEPT SELECT * FROM b.\"{n}\")"
                )
            ),
            0,
            "{n}"
        );
    }
}

#[test]
fn an_existing_staging_database_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let source = backup(dir.path());
    let workspace = dir.path().join("migration");
    import_snapshot(&source, &workspace).unwrap();
    let staged = std::fs::read(workspace.join("staging.sqlite")).unwrap();
    assert!(matches!(
        import_snapshot(&source, &workspace),
        Err(ImportError::StagingExists(_))
    ));
    assert_eq!(
        std::fs::read(workspace.join("staging.sqlite")).unwrap(),
        staged
    );
}

#[test]
fn a_left_over_partial_staging_file_is_replaced_not_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("migration");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("staging.sqlite.partial"), b"interrupted").unwrap();
    let report = import_snapshot(&backup(dir.path()), &workspace).unwrap();
    assert_matches_manifest(&report.staging);
}

#[test]
fn a_refused_backup_creates_no_staging_database() {
    let dir = tempfile::tempdir().unwrap();
    let source = backup(dir.path());
    Connection::open(&source)
        .unwrap()
        .pragma_update(None, "user_version", 28)
        .unwrap();
    let workspace = dir.path().join("migration");
    assert!(matches!(
        import_snapshot(&source, &workspace),
        Err(ImportError::Snapshot(SnapshotError::NewerSchema {
            found: 28
        }))
    ));
    assert!(!workspace.join("staging.sqlite").exists());
}

#[test]
fn orphaned_references_are_reported_not_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let source = backup(dir.path());
    // Flutter's SQLite leaves foreign keys off (no SQLITE_DEFAULT_FOREIGN_KEYS); the bundled Rust build turns them on.
    let conn = Connection::open(&source).unwrap();
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    conn.execute("INSERT INTO media_item_tags (media_item_id, tag_id, updated_at) VALUES ('med-gone', 'tag-fav', 1)", []).unwrap();
    drop(conn);
    let report = import_snapshot(&source, &dir.path().join("migration")).unwrap();
    assert!(
        report
            .relationship_warnings
            .iter()
            .any(|w| w.contains("media_item_tags") && w.contains("media_items")),
        "{:?}",
        report.relationship_warnings
    );
    let conn = Connection::open(&report.staging).unwrap();
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM media_item_tags WHERE media_item_id = 'med-gone'"
        ),
        1
    );
}

fn nothing_staged(workspace: &Path) {
    assert!(!workspace.join("staging.sqlite").exists());
    assert!(
        !workspace.join("staging.sqlite.partial").exists(),
        "a failed import cleans up its partial file"
    );
}

#[test]
fn a_full_disk_stops_the_import_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("migration");
    // SQLite's page limit gives a real SQLITE_FULL partway through the copy.
    let result = import_snapshot_with(
        &backup(dir.path()),
        &workspace,
        &ImportOptions {
            page_limit: Some(40),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(ImportError::DiskFull)), "{result:?}");
    nothing_staged(&workspace);
    // With room, the same workspace imports normally afterwards.
    assert_matches_manifest(
        &import_snapshot(&backup(dir.path()), &workspace)
            .unwrap()
            .staging,
    );
}

#[test]
fn an_import_reports_bounded_progress_and_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let seen = std::sync::Mutex::new(Vec::new());
    let progress = |done: usize, total: usize| seen.lock().unwrap().push((done, total));
    import_snapshot_with(
        &backup(dir.path()),
        &dir.path().join("a"),
        &ImportOptions {
            progress: Some(&progress),
            ..Default::default()
        },
    )
    .unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 19, "one step per table");
    assert_eq!(seen.last(), Some(&(19, 19)));
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0));

    let cancel = Arc::new(AtomicBool::new(false));
    let stop_after_three = |done: usize, _| {
        if done == 3 {
            cancel.store(true, Ordering::SeqCst)
        }
    };
    let workspace = dir.path().join("b");
    let result = import_snapshot_with(
        &backup(dir.path()),
        &workspace,
        &ImportOptions {
            cancel: cancel.clone().into(),
            progress: Some(&stop_after_three),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(ImportError::Cancelled)), "{result:?}");
    nothing_staged(&workspace);
}

#[test]
fn a_report_that_cannot_be_written_leaves_nothing_staged() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("migration");
    std::fs::create_dir_all(workspace.join("import-report.json")).unwrap(); // a directory, so writing the file fails
    let result = import_snapshot(&backup(dir.path()), &workspace);
    assert!(matches!(result, Err(ImportError::Io(_))), "{result:?}");
    nothing_staged(&workspace);
}

#[test]
fn a_copy_that_changes_during_the_import_leaves_nothing_staged() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("migration");
    let copy = workspace.join("source.sqlite");
    // Bytes appended after the last page don't change what SQLite reads, only the checksum.
    let tamper = |done: usize, _| {
        if done == 1 {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&copy)
                .unwrap()
                .write_all(b"x")
                .unwrap();
        }
    };
    let result = import_snapshot_with(
        &backup(dir.path()),
        &workspace,
        &ImportOptions {
            progress: Some(&tamper),
            ..Default::default()
        },
    );
    assert!(
        matches!(result, Err(ImportError::SourceChanged)),
        "{result:?}"
    );
    nothing_staged(&workspace);
}

#[test]
fn import_and_snapshot_errors_keep_paths_and_found_text_out_of_the_log() {
    let path = || PathBuf::from("/Users/marker/backup.sqlite");
    let sqlite = || rusqlite::Error::InvalidColumnName("marker".into());
    for (error, expected) in [
        (
            ImportError::StagingExists(path()),
            "a staging database already exists",
        ),
        (
            ImportError::StagingCheck("marker".into()),
            "the staging database failed its checks",
        ),
        (
            ImportError::Storage(scanner_storage::StorageError::Exists(path())),
            "the file already exists",
        ),
        (
            ImportError::Sqlite(sqlite()),
            "SQLite: a value or statement wasn't accepted",
        ),
        (
            ImportError::Io(std::io::Error::other("marker")),
            "input/output error: other error",
        ),
        (
            ImportError::Snapshot(SnapshotError::Corrupt("marker".into())),
            "the database is damaged",
        ),
        (
            ImportError::Snapshot(SnapshotError::NotFlutter("marker".into())),
            "not a MyMediaScanner database",
        ),
        (
            ImportError::Snapshot(SnapshotError::Io(std::io::Error::other("marker"))),
            "cannot read the file: other error",
        ),
        (
            ImportError::Snapshot(SnapshotError::Sqlite(sqlite())),
            "SQLite: a value or statement wasn't accepted",
        ),
        // These hold nothing of the user's, so the log has the whole message.
        (
            ImportError::Mismatch {
                table: "media_items".into(),
                missing: 1,
                extra: 2,
            },
            "table media_items: 1 source rows are missing from the staging copy and 2 rows differ or are extra",
        ),
        (
            ImportError::DiskFull,
            "the disk is full; the import stopped and nothing was kept",
        ),
        (
            ImportError::Snapshot(SnapshotError::NewerSchema { found: 30 }),
            "the backup uses MyMediaScanner schema 30, newer than this build can import (up to 27)",
        ),
        (
            ImportError::Snapshot(SnapshotError::RustDatabase),
            "this is a Rusty Media Scanner database, not a MyMediaScanner backup",
        ),
    ] {
        assert!(!error.for_log().contains("marker"), "{error:?}");
        assert_eq!(error.for_log(), expected, "{error:?}");
    }
}
