//! Phase 1 exit gate: import, query, mutate, back up, restore and restart a complete fixture through
//! the command-line harness. Every command is a separate process, so every step is a restart.

use std::path::Path;
use std::process::Command;

use rusqlite::Connection;

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

fn run(data: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_rms-storage"))
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn titles(listing: &str) -> Vec<&str> {
    listing
        .lines()
        .map(|l| l.split('\t').nth(1).unwrap())
        .collect()
}

/// Rows in `a` but not in `b` (every column and its storage class), per table.
fn difference(conn: &Connection, table: &str, a: &str, b: &str) -> i64 {
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info(?1)")
        .unwrap()
        .query_map([table], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let typed = columns
        .iter()
        .map(|c| format!("\"{c}\", typeof(\"{c}\")"))
        .collect::<Vec<_>>()
        .join(", ");
    conn.query_row(&format!("SELECT count(*) FROM (SELECT {typed} FROM {a}.\"{table}\" EXCEPT SELECT {typed} FROM {b}.\"{table}\")"), [], |r| r.get(0)).unwrap()
}

#[test]
fn the_fixture_survives_import_mutation_backup_restore_and_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let backup_source = tmp.path().join("flutter-backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &backup_source).unwrap();

    let imported = run(&data, &["import", backup_source.to_str().unwrap()]);
    assert!(imported.contains("media_items\t8"), "{imported}");
    // The preview comes before activation: pending work and what needs attention.
    assert!(
        imported.contains("attention\tselect the rip library folder (2 albums)"),
        "{imported}"
    );
    assert!(
        imported.contains("attention\tsync stays paused (35 pending changes, 2 conflicts)"),
        "{imported}"
    );
    assert!(
        imported.contains(
            "media\tnot on this computer\t/fixtures/library/Fixture Various/Fixture Double Album"
        ),
        "{imported}"
    );
    let listing = run(&data, &["list"]);
    assert_eq!(titles(&listing).len(), 7, "7 live items: {listing}");
    assert_eq!(run(&data, &["search", "Ünïcødé"]).lines().count(), 1);

    let id = run(&data, &["add", "music", "Homogenic"]).trim().to_owned();
    run(&data, &["rename", &id, "Homogenic (Remastered)"]);
    run(&data, &["delete", "med-film-1"]);
    let before_backup = run(&data, &["list"]);
    assert!(
        before_backup.contains("Homogenic (Remastered)") && !before_backup.contains("med-film-1")
    );

    let backup = tmp.path().join("rusty-backup.sqlite");
    run(&data, &["backup", backup.to_str().unwrap()]);
    run(&data, &["add", "film", "Added after the backup"]);
    run(&data, &["restore", backup.to_str().unwrap()]);
    assert_eq!(
        run(&data, &["list"]),
        before_backup,
        "the restore brings back exactly the backed-up state"
    );
    assert_eq!(
        titles(&run(&data, &["search", "remastered"])),
        ["Homogenic (Remastered)"],
        "search works on the restored copy"
    );
    assert_eq!(
        titles(&run(&data, &["search", "homogenic"])),
        ["Homogenic (Remastered)"],
        "a word the old and new titles share stays searchable"
    );
    assert!(
        run(&data, &["search", "Sequel"]).is_empty(),
        "soft-deleted items stay out of search"
    );
    assert!(run(&data, &["check"]).starts_with("ok"));

    // No unexplained differences from the Flutter fixture: only the three mutations, and their log rows.
    let conn = Connection::open(data.join("library.sqlite")).unwrap();
    // Compare against the copy the import read (never the committed fixture), and prove the copy is unchanged.
    assert_eq!(
        std::fs::read(&backup_source).unwrap(),
        std::fs::read(SNAPSHOT_26).unwrap(),
        "the backup that was imported is unchanged"
    );
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        [format!(
            "file:{}?mode=ro&immutable=1",
            backup_source.display()
        )],
    )
    .unwrap();
    let tables: Vec<String> = conn.prepare("SELECT name FROM src.sqlite_master WHERE type = 'table' AND name NOT GLOB 'media_items_fts*' ORDER BY name").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(tables.len(), 19);
    for table in &tables {
        let (gone, new) = (
            difference(&conn, table, "src", "main"),
            difference(&conn, table, "main", "src"),
        );
        let expected = match table.as_str() {
            "media_items" => (1, 2), // med-film-1 soft-deleted (changed); plus the added album
            "sync_log" => (0, 3),    // insert, update and delete, all pending
            _ => (0, 0),
        };
        assert_eq!((gone, new), expected, "{table}");
    }
    let pending: i64 = conn
        .query_row(
            "SELECT count(*) FROM sync_log WHERE synced = 0 AND created_at > 1797534845818",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pending, 3);
    // The library the restore replaced is kept. (The import went into an empty data directory, so it replaced nothing.)
    assert_eq!(std::fs::read_dir(data.join("previous")).unwrap().count(), 1);
}

#[test]
fn bad_input_fails_with_a_message_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rms-storage"))
        .arg("--data-dir")
        .arg(tmp.path())
        .args(["import", "/no/such/backup.sqlite"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("cannot read"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = Command::new(env!("CARGO_BIN_EXE_rms-storage"))
        .arg("--data-dir")
        .arg(tmp.path())
        .arg("frobnicate")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn the_default_data_directory_is_ours_not_mymediascanners() {
    let dir =
        scanner_storage::default_data_dir().expect("a home directory in the test environment");
    let text = dir.to_string_lossy().to_lowercase();
    assert!(!text.contains("mymediascanner"), "{text}");
    #[cfg(target_os = "macos")]
    assert!(
        dir.ends_with(format!(
            "Library/Application Support/{}",
            scanner_storage::BUNDLE_ID
        )),
        "{}",
        dir.display()
    );
}
