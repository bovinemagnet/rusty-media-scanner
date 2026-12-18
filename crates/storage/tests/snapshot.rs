use std::path::{Path, PathBuf};

use rusqlite::Connection;
use scanner_storage::{SnapshotError, inspect_snapshot, open};

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";
const MANIFEST_26: &str = "../../tests/fixtures/flutter-schema-26-populated/manifest.json";
const FLUTTER_27: &str = include_str!("../../../tests/fixtures/flutter-schema-27/schema.sql");
const SNAPSHOT_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
const SNAPSHOT_27_SHA256: &str = "1b09a280944d1a434f26ba2c707570b7e6946d1bb5ff9db23eae4fb53031b6c0";
const SNAPSHOT_26_SHA256: &str = "46ef3567933a4f88c9d77de43643b27cfe3b949b4c6a16888834352f420dc709";

fn copy_snapshot(dir: &Path) -> PathBuf {
    // Characters a SQLite URI must encode. Windows doesn't allow `?` in a file name, so it gets `#`.
    let path = dir.join(if cfg!(windows) {
        "backup with spaces & ünïcode #.sqlite"
    } else {
        "backup with spaces & ünïcode?#.sqlite"
    });
    std::fs::copy(SNAPSHOT_26, &path).unwrap();
    path
}

fn flutter_27(dir: &Path, user_version: u32) -> PathBuf {
    let path = dir.join("schema27.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(FLUTTER_27).unwrap();
    conn.pragma_update(None, "user_version", user_version)
        .unwrap();
    path
}

fn sidecars(path: &Path) -> Vec<String> {
    ["-journal", "-wal", "-shm"]
        .iter()
        .map(|s| format!("{}{s}", path.display()))
        .filter(|p| Path::new(p).exists())
        .collect()
}

#[test]
fn the_populated_schema_27_snapshot_written_by_mymediascanner_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot27.sqlite");
    std::fs::copy(SNAPSHOT_27, &path).unwrap();
    let report = inspect_snapshot(&path).unwrap();
    assert_eq!(
        (report.flutter_schema, report.sha256.as_str()),
        (27, SNAPSHOT_27_SHA256)
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(MANIFEST_26).unwrap()).unwrap();
    for (table, rows) in manifest["row_counts"].as_object().unwrap() {
        assert_eq!(
            report.table(table).unwrap().rows,
            rows.as_u64().unwrap(),
            "{table}: same data as schema 26"
        );
    }
    assert!(sidecars(&path).is_empty(), "{:?}", sidecars(&path));
}

#[test]
fn the_populated_schema_26_snapshot_matches_its_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_snapshot(dir.path());
    let before = std::fs::read(&path).unwrap();
    let report = inspect_snapshot(&path).unwrap();

    assert_eq!(report.flutter_schema, 26);
    assert_eq!(report.sha256, SNAPSHOT_26_SHA256);
    assert_eq!(report.size_bytes, before.len() as u64);
    assert_eq!(report.tables.len(), 19);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(MANIFEST_26).unwrap()).unwrap();
    for (table, rows) in manifest["row_counts"].as_object().unwrap() {
        assert_eq!(
            report.table(table).unwrap().rows,
            rows.as_u64().unwrap(),
            "{table}"
        );
    }
    assert!(
        report.table("sync_log").unwrap().rows >= manifest["sync_log_min_rows"].as_u64().unwrap()
    );
    for (table, ids) in manifest["soft_deleted"].as_object().unwrap() {
        assert_eq!(
            report.table(table).unwrap().deleted,
            Some(ids.as_array().unwrap().len() as u64),
            "{table}"
        );
    }
    assert_eq!(
        report.table("barcode_cache").unwrap().deleted,
        None,
        "no deleted column"
    );

    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "inspection must not change the snapshot"
    );
    assert!(sidecars(&path).is_empty(), "{:?}", sidecars(&path));
}

#[test]
fn an_empty_schema_27_database_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let report = inspect_snapshot(&flutter_27(dir.path(), 27)).unwrap();
    assert_eq!(report.flutter_schema, 27);
    assert!(report.tables.iter().all(|t| t.rows == 0));
}

#[test]
fn newer_and_older_schemas_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = flutter_27(dir.path(), 28);
    assert!(matches!(
        inspect_snapshot(&path),
        Err(SnapshotError::NewerSchema { found: 28 })
    ));
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 25)
        .unwrap();
    assert!(matches!(
        inspect_snapshot(&path),
        Err(SnapshotError::OlderSchema { found: 25 })
    ));
}

#[test]
fn files_that_are_not_sqlite_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    std::fs::write(
        &path,
        "these are not the bytes you are looking for, not at all",
    )
    .unwrap();
    assert!(matches!(
        inspect_snapshot(&path),
        Err(SnapshotError::NotSqlite)
    ));
    std::fs::write(&path, b"").unwrap();
    assert!(matches!(
        inspect_snapshot(&path),
        Err(SnapshotError::NotSqlite)
    ));
    assert!(matches!(
        inspect_snapshot(&dir.path().join("missing.sqlite")),
        Err(SnapshotError::Io(_))
    ));
}

#[test]
fn a_truncated_snapshot_is_reported_as_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("truncated.sqlite");
    let bytes = std::fs::read(SNAPSHOT_26).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    assert!(
        matches!(inspect_snapshot(&path), Err(SnapshotError::Corrupt(_))),
        "{:?}",
        inspect_snapshot(&path)
    );
}

#[test]
fn damage_that_only_the_integrity_check_sees_is_reported() {
    // The barcode index is relabelled as a title index: every query still works and every count
    // is right, but the index entries no longer match their rows.
    let dir = tempfile::tempdir().unwrap();
    let path = copy_snapshot(dir.path());
    Connection::open(&path).unwrap().execute_batch("PRAGMA writable_schema = ON;
        UPDATE sqlite_master SET sql = 'CREATE INDEX idx_media_items_barcode ON media_items (title)' WHERE name = 'idx_media_items_barcode';").unwrap();
    match inspect_snapshot(&path) {
        Err(SnapshotError::Corrupt(msg)) => {
            assert!(msg.contains("idx_media_items_barcode"), "{msg}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_copy_with_unapplied_journal_or_wal_content_is_refused() {
    // `immutable=1` would ignore these files, so a copied live database could pass with stale content.
    for sidecar in ["-wal", "-journal"] {
        let dir = tempfile::tempdir().unwrap();
        let path = copy_snapshot(dir.path());
        let extra = PathBuf::from(format!("{}{sidecar}", path.display()));
        std::fs::write(&extra, b"pending pages").unwrap();
        match inspect_snapshot(&path) {
            Err(SnapshotError::Incomplete(msg)) => assert!(msg.contains(sidecar), "{msg}"),
            other => panic!("{sidecar}: {other:?}"),
        }
        // An empty sidecar holds nothing to apply.
        std::fs::write(&extra, b"").unwrap();
        assert!(inspect_snapshot(&path).is_ok(), "{sidecar} empty");
    }
}

#[test]
fn a_checkpointed_wal_mode_file_without_a_wal_is_complete() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_snapshot(dir.path());
    let conn = Connection::open(&path).unwrap();
    let _: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
        .unwrap();
    drop(conn); // closing checkpoints and removes the -wal and -shm files
    assert_eq!(std::fs::read(&path).unwrap()[18], 2, "header says WAL");
    assert!(sidecars(&path).is_empty());
    assert_eq!(
        inspect_snapshot(&path)
            .unwrap()
            .table("media_items")
            .unwrap()
            .rows,
        8
    );
}

#[test]
fn rust_and_foreign_databases_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let ours = dir.path().join("library.sqlite");
    drop(open(&ours).unwrap());
    assert!(matches!(
        inspect_snapshot(&ours),
        Err(SnapshotError::RustDatabase)
    ));
    let other = dir.path().join("other.sqlite");
    Connection::open(&other)
        .unwrap()
        .execute_batch(
            "PRAGMA application_id = 1234; PRAGMA user_version = 26; CREATE TABLE t (x);",
        )
        .unwrap();
    assert!(matches!(
        inspect_snapshot(&other),
        Err(SnapshotError::ForeignApplication(1234))
    ));
}

#[test]
fn a_missing_table_or_column_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_snapshot(dir.path());
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE series")
        .unwrap();
    match inspect_snapshot(&path) {
        Err(SnapshotError::NotFlutter(msg)) => assert!(msg.contains("series"), "{msg}"),
        other => panic!("{other:?}"),
    }

    let path = flutter_27(&dir.path().join("x").tap_mkdir(), 27);
    Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE tags DROP COLUMN colour")
        .unwrap();
    match inspect_snapshot(&path) {
        Err(SnapshotError::NotFlutter(msg)) => assert!(msg.contains("tags.colour"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_tables_and_columns_are_warnings_not_failures() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_snapshot(dir.path());
    Connection::open(&path).unwrap().execute_batch("ALTER TABLE media_items ADD COLUMN x_future TEXT; CREATE TABLE x_new_feature (id TEXT)").unwrap();
    let report = inspect_snapshot(&path).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("media_items.x_future")),
        "{:?}",
        report.warnings
    );
    assert!(
        report.warnings.iter().any(|w| w.contains("x_new_feature")),
        "{:?}",
        report.warnings
    );
}

trait TapMkdir {
    fn tap_mkdir(self) -> PathBuf;
}
impl TapMkdir for PathBuf {
    fn tap_mkdir(self) -> PathBuf {
        std::fs::create_dir_all(&self).unwrap();
        self
    }
}
