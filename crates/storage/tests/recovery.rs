use std::path::{Path, PathBuf};

use rusqlite::Connection;
use scanner_storage::{
    APPLICATION_ID, BackupOptions, DataDir, Failpoint, ItemCounts, NewMediaItem, Recovery,
    StorageError, backup_to, backup_to_with, media_items, preview_restore, validate_backup,
};

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

fn item(title: &str) -> NewMediaItem {
    NewMediaItem {
        barcode: "5099749534728".into(),
        barcode_type: "ean13".into(),
        media_type: "music".into(),
        title: title.into(),
        ..Default::default()
    }
}

fn titles(dir: &DataDir) -> Vec<String> {
    let db = dir.open().unwrap();
    let titles = db.call(|c| {
        media_items::list(c)
            .unwrap()
            .into_iter()
            .map(|r| r.title)
            .collect()
    });
    db.close().unwrap();
    titles
}

/// A data directory whose active library holds one item called `title`.
fn library(root: &Path, title: &'static str) -> DataDir {
    let dir = DataDir::new(root);
    let db = dir.open().unwrap();
    db.call(move |c| media_items::add(c, &item(title), 1).unwrap());
    db.close().unwrap();
    dir
}

fn flutter_backup(root: &Path) -> PathBuf {
    let path = root.join("flutter-backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &path).unwrap();
    path
}

fn previous(dir: &DataDir) -> Vec<PathBuf> {
    std::fs::read_dir(dir.previous_dir())
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default()
}

#[test]
fn a_backup_is_a_complete_validated_copy_and_never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let dest = tmp.path().join("backups/rusty.sqlite");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let db = dir.open().unwrap();
    let d = dest.clone();
    let info = db.call(move |c| backup_to(c, &d)).unwrap();
    assert_eq!(info.media_items, 1);
    assert_eq!(validate_backup(&dest).unwrap().sha256, info.sha256);
    assert!(!PathBuf::from(format!("{}.partial", dest.display())).exists());
    let d = dest.clone();
    assert!(
        db.call(move |c| backup_to(c, &d)).is_err(),
        "an existing backup is never overwritten"
    );
    db.close().unwrap();
    // The backup is a Rust database with the same contents and ledger.
    let copy = scanner_storage::open(&dest).unwrap();
    assert_eq!(media_items::list(&copy).unwrap()[0].title, "Homogenic");
    assert_eq!(
        copy.query_row("SELECT count(*) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        i64::from(scanner_storage::SCHEMA_VERSION)
    );
}

#[test]
fn validation_refuses_what_restore_must_not_activate() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        matches!(
            validate_backup(&flutter_backup(tmp.path())),
            Err(StorageError::NotRustDatabase)
        ),
        "Flutter backups go through import"
    );
    let junk = tmp.path().join("junk.sqlite");
    std::fs::write(
        &junk,
        b"not a database at all, just some bytes that are long enough to look like one maybe",
    )
    .unwrap();
    assert!(validate_backup(&junk).is_err());
    let newer = tmp.path().join("newer.sqlite");
    drop(scanner_storage::open(&newer).unwrap());
    Connection::open(&newer)
        .unwrap()
        .execute("INSERT INTO schema_migrations VALUES (99, 'future', 0)", [])
        .unwrap();
    assert!(matches!(
        validate_backup(&newer),
        Err(StorageError::NewerSchema { found: 99, .. })
    ));
    let before = std::fs::read(&newer).unwrap();
    let _ = validate_backup(&newer);
    assert_eq!(
        std::fs::read(&newer).unwrap(),
        before,
        "validation never writes"
    );
}

#[test]
fn importing_and_activating_a_flutter_backup_keeps_the_previous_library() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Rust-only item");
    let report = dir
        .import(&flutter_backup(tmp.path()), "flutter-1")
        .unwrap();
    assert!(report.staging.starts_with(dir.workspace("flutter-1")));
    dir.activate(&report.staging, None).unwrap();
    let now = titles(&dir);
    assert!(now.iter().any(|t| t.starts_with("Fixture Film")), "{now:?}");
    assert!(!now.contains(&"Rust-only item".to_string()));
    let kept = previous(&dir);
    assert_eq!(kept.len(), 1, "the replaced library is kept");
    assert_eq!(
        media_items::list(&scanner_storage::open(&kept[0]).unwrap()).unwrap()[0].title,
        "Rust-only item"
    );
    assert!(
        !report.staging.exists(),
        "the staged file was moved, not copied"
    );
}

#[test]
fn a_backup_restores_into_place() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Before");
    let backup = tmp.path().join("before.sqlite");
    let db = dir.open().unwrap();
    let b = backup.clone();
    db.call(move |c| backup_to(c, &b)).unwrap();
    db.call(|c| {
        let id = media_items::list(c).unwrap()[0].id.clone();
        media_items::rename(c, &id, "After", 2).unwrap()
    });
    db.close().unwrap();
    let staged = dir.stage_restore(&backup, "restore-1").unwrap();
    assert!(backup.exists(), "the user's backup file is only copied");
    dir.activate(&staged, None).unwrap();
    assert_eq!(titles(&dir), ["Before"]);
}

#[test]
fn a_write_protected_backup_restores_to_a_library_that_takes_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let backup = tmp.path().join("protected.sqlite");
    let db = dir.open().unwrap();
    let b = backup.clone();
    db.call(move |c| backup_to(c, &b)).unwrap();
    db.close().unwrap();
    let original = std::fs::read(&backup).unwrap();
    let writable = std::fs::metadata(&backup).unwrap().permissions();
    let mut protected = writable.clone();
    protected.set_readonly(true);
    std::fs::set_permissions(&backup, protected).unwrap();

    let staged = dir.stage_restore(&backup, "restore-1").unwrap();
    dir.activate(&staged, None).unwrap();
    let db = dir.open().expect("the restored library can be written");
    db.call(|c| media_items::add(c, &item("Blue Train"), 2))
        .unwrap();
    db.close().unwrap();
    assert_eq!(titles(&dir).len(), 2);
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    assert!(
        std::fs::metadata(&backup).unwrap().permissions().readonly(),
        "the backup is left as it was"
    );
    std::fs::set_permissions(&backup, writable).unwrap();
}

#[test]
fn a_staged_restore_is_opened_and_counted_before_anything_is_swapped() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let backup = tmp.path().join("b.sqlite");
    let db = dir.open().unwrap();
    let b = backup.clone();
    db.call(move |c| -> Result<(), StorageError> {
        let wished = media_items::add(c, &item("Wished for"), 2)?;
        c.execute(
            "UPDATE media_items SET ownership_status = 'wishlist' WHERE id = ?1",
            [wished],
        )?;
        let binned = media_items::add(c, &item("Thrown away"), 3)?;
        media_items::soft_delete(c, &binned, 4)?;
        backup_to(c, &b)?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let staged = dir.stage_restore(&backup, "restore-1").unwrap();
    assert_eq!(
        preview_restore(&staged).unwrap(),
        ItemCounts {
            collection: 1,
            wishlist: 1,
            trash: 1
        }
    );
    dir.activate(&staged, None).expect("it was closed again");

    // Passes every check of a backup, but can't be brought up to date: found out before the swap.
    let unusable = tmp.path().join("unusable.sqlite");
    let conn = rusqlite::Connection::open(&unusable).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL);
         INSERT INTO schema_migrations VALUES (1, 'one', 1);
         CREATE TABLE media_items (id TEXT, deleted INTEGER, ownership_status TEXT);",
    )
    .unwrap();
    conn.pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    conn.close().unwrap();
    let staged = dir.stage_restore(&unusable, "restore-2").unwrap();
    assert!(preview_restore(&staged).is_err());
}

#[test]
fn a_backup_with_unapplied_journal_or_wal_content_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let backup = tmp.path().join("b.sqlite");
    let db = dir.open().unwrap();
    let b = backup.clone();
    db.call(move |c| backup_to(c, &b)).unwrap();
    db.close().unwrap();
    for sidecar in ["-wal", "-journal"] {
        let extra = PathBuf::from(format!("{}{sidecar}", backup.display()));
        std::fs::write(&extra, b"pending pages").unwrap();
        assert!(
            matches!(validate_backup(&backup), Err(StorageError::InvalidBackup(m)) if m.contains(sidecar)),
            "{sidecar}"
        );
        std::fs::remove_file(&extra).unwrap();
    }
    assert!(validate_backup(&backup).is_ok());
}

#[test]
fn recovery_refuses_to_guess_when_every_file_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Old");
    let report = dir.import(&flutter_backup(tmp.path()), "f").unwrap();
    assert!(
        dir.activate(&report.staging, Some(Failpoint::AfterJournal))
            .is_err()
    );
    // A previous file appears that the journal says will be created later: the state is not one activation makes.
    let journal = std::fs::read_to_string(tmp.path().join("data/activation.journal")).unwrap();
    let previous = journal
        .lines()
        .find_map(|l| l.strip_prefix("previous="))
        .unwrap();
    std::fs::copy(dir.active(), previous).unwrap();
    assert!(matches!(dir.recover(), Err(StorageError::Activation(_))));
    assert_eq!(titles_without_recovery(&dir), ["Old"], "nothing was moved");
}

fn titles_without_recovery(dir: &DataDir) -> Vec<String> {
    media_items::list(&scanner_storage::open(&dir.active()).unwrap())
        .unwrap()
        .into_iter()
        .map(|r| r.title)
        .collect()
}

#[test]
fn a_flutter_backup_is_refused_by_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path().join("data"));
    assert!(matches!(
        dir.stage_restore(&flutter_backup(tmp.path()), "r"),
        Err(StorageError::NotRustDatabase)
    ));
}

#[test]
fn every_interrupted_activation_recovers_to_one_complete_library() {
    for (failpoint, expected, recovery) in [
        (Failpoint::AfterJournal, "Old", Recovery::RolledBack),
        (Failpoint::AfterMovedAside, "New", Recovery::RolledForward),
        (Failpoint::AfterStagedIn, "New", Recovery::RolledForward),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = library(&tmp.path().join("data"), "Old");
        let new = library(&tmp.path().join("other"), "New").active();
        let staged = dir.workspace("w").join("staged.sqlite");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::rename(&new, &staged).unwrap();

        assert!(
            dir.activate(&staged, Some(failpoint)).is_err(),
            "{failpoint:?}"
        );
        // Startup recovers before it opens, so no empty library is ever created.
        assert_eq!(dir.recover().unwrap(), recovery, "{failpoint:?}");
        assert_eq!(
            dir.recover().unwrap(),
            Recovery::NothingToDo,
            "recovery is idempotent"
        );
        assert_eq!(titles(&dir), [expected], "{failpoint:?}");
        if expected == "New" {
            assert_eq!(previous(&dir).len(), 1, "{failpoint:?}: old library kept");
        }
    }
}

#[test]
fn opening_after_an_interruption_recovers_first() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Old");
    let report = dir.import(&flutter_backup(tmp.path()), "f").unwrap();
    assert!(
        dir.activate(&report.staging, Some(Failpoint::AfterMovedAside))
            .is_err()
    );
    assert!(!dir.active().exists(), "mid-swap there is no active file");
    // `open` must not create an empty library here.
    assert!(titles(&dir).iter().any(|t| t.starts_with("Fixture Film")));
}

#[test]
fn activation_refuses_a_stale_journal_beside_either_file_and_paths_outside_the_data_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Old");
    let report = dir.import(&flutter_backup(tmp.path()), "f").unwrap();
    let stale = PathBuf::from(format!("{}-journal", dir.active().display()));
    std::fs::write(&stale, b"hot").unwrap();
    assert!(dir.activate(&report.staging, None).is_err());
    std::fs::remove_file(&stale).unwrap();
    let outside = tmp.path().join("outside.sqlite");
    std::fs::copy(&report.staging, &outside).unwrap();
    assert!(
        dir.activate(&outside, None).is_err(),
        "staged files must come from a workspace"
    );
    assert_eq!(titles(&dir), ["Old"], "nothing changed");
    dir.activate(&report.staging, None).unwrap();
}

#[test]
fn a_full_disk_stops_a_backup_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let dest = tmp.path().join("rusty.sqlite");
    let db = dir.open().unwrap();
    let d = dest.clone();
    // SQLite's page limit on the destination gives a real SQLITE_FULL partway through the copy.
    let result = db.call(move |c| {
        backup_to_with(
            c,
            &d,
            &BackupOptions {
                page_limit: Some(5),
                ..Default::default()
            },
        )
    });
    assert!(matches!(result, Err(StorageError::DiskFull)), "{result:?}");
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        1,
        "only the data directory: no backup, no partial"
    );
    // With room, the same destination works afterwards.
    let d = dest.clone();
    db.call(move |c| backup_to(c, &d)).unwrap();
    db.close().unwrap();
}

#[test]
fn a_journal_cut_short_by_a_crash_is_discarded_because_nothing_had_moved() {
    // `activate` writes and syncs the whole journal before it moves anything, so a crash while
    // writing it leaves an empty or partial journal and an untouched library.
    for text in ["", "staged=/somewhere/work/restore/resto"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = library(tmp.path(), "Homogenic");
        std::fs::write(tmp.path().join("activation.journal"), text).unwrap();
        assert!(
            matches!(dir.recover(), Ok(Recovery::RolledBack)),
            "{text:?}"
        );
        assert!(!tmp.path().join("activation.journal").exists());
        assert_eq!(titles(&dir), ["Homogenic"], "the app can start: {text:?}");
    }
}

#[test]
fn a_data_dir_says_whether_it_holds_a_library_and_creates_nothing_to_find_out() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = DataDir::new(tmp.path().join("missing"));
    assert!(!missing.has_library());
    assert!(!tmp.path().join("missing").exists(), "nothing was created");

    let root = tmp.path().join("settings-only");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("settings.json"), "{}").unwrap();
    assert!(
        !DataDir::new(&root).has_library(),
        "settings aren't a library"
    );

    let dir = library(&tmp.path().join("data"), "Old");
    assert!(dir.has_library());

    // Stopped mid-swap, there is no active file, but there is a library to recover.
    let report = dir.import(&flutter_backup(tmp.path()), "f").unwrap();
    assert!(
        dir.activate(&report.staging, Some(Failpoint::AfterMovedAside))
            .is_err()
    );
    assert!(!dir.active().exists());
    assert!(dir.has_library());
}

#[test]
fn opening_says_what_recovery_did() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Old");
    let report = dir.import(&flutter_backup(tmp.path()), "f").unwrap();
    assert!(
        dir.activate(&report.staging, Some(Failpoint::AfterMovedAside))
            .is_err()
    );
    let (db, recovery) = dir.open_reporting().unwrap();
    assert_eq!(recovery, Recovery::RolledForward);
    db.close().unwrap();
    let (db, recovery) = dir.open_reporting().unwrap();
    assert_eq!(recovery, Recovery::NothingToDo);
    db.close().unwrap();
}

#[test]
fn a_shared_database_closes_once_the_others_let_go_and_otherwise_comes_back() {
    use scanner_storage::{Database, SharedClose};
    use std::sync::Arc;
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Old");

    // Held elsewhere for longer than the wait: it comes back, still open.
    let db = Arc::new(dir.open().unwrap());
    let other = db.clone();
    let db = match Database::close_shared(db, Duration::from_millis(50)) {
        SharedClose::InUse(db) => db,
        SharedClose::Closed(result) => panic!("closed while in use: {result:?}"),
    };
    assert_eq!(db.call(|c| media_items::list(c).unwrap().len()), 1);
    drop(other);

    // Held by a call that finishes during the wait: it closes, and the file can move.
    let busy = db.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        busy.call(|c| media_items::list(c).unwrap().len())
    });
    match Database::close_shared(db, Duration::from_secs(10)) {
        SharedClose::Closed(result) => result.unwrap(),
        SharedClose::InUse(_) => panic!("still in use"),
    }
    assert_eq!(worker.join().unwrap(), 1);
    let new = library(&tmp.path().join("other"), "New").active();
    let staged = dir.workspace("w").join("staged.sqlite");
    std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
    std::fs::rename(&new, &staged).unwrap();
    dir.activate(&staged, None).unwrap();
    assert_eq!(titles(&dir), ["New"]);
}

#[test]
fn a_finished_import_keeps_its_report_but_not_a_second_copy_of_the_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path().join("data"));
    dir.import(&flutter_backup(tmp.path()), "import-1").unwrap();
    let mut left: Vec<_> = std::fs::read_dir(dir.workspace("import-1"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["import-report.json", "staging.sqlite"]);
}

#[test]
fn a_cancelled_import_and_a_discarded_one_leave_nothing_in_the_data_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let backup = flutter_backup(tmp.path());
    let cancel = scanner_storage::Cancel::when(|| true);
    let options = scanner_storage::ImportOptions {
        cancel,
        ..Default::default()
    };
    let stopped = dir.import_with(&backup, "import-1", &options);
    assert!(
        matches!(stopped, Err(scanner_storage::ImportError::Cancelled)),
        "{stopped:?}"
    );
    dir.discard("import-1").unwrap();
    dir.import(&backup, "import-2").unwrap();
    dir.discard("import-2").unwrap();
    // One that never made its workspace is fine too.
    dir.discard("import-3").unwrap();
    let left: Vec<_> = std::fs::read_dir(tmp.path().join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["library.sqlite"]);
    assert_eq!(titles(&dir), ["Homogenic"]);
}

#[test]
fn discarding_keeps_other_workspaces_and_whatever_a_recovery_still_needs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let backup = flutter_backup(tmp.path());
    dir.import(&backup, "import-1").unwrap();
    let staged = dir.import(&backup, "import-2").unwrap().staging;
    dir.discard("import-1").unwrap();
    assert!(!dir.workspace("import-1").exists());
    assert!(staged.exists());
    // Stopped between the renames, only the staged file and the previous one are left.
    dir.activate(&staged, Some(Failpoint::AfterMovedAside))
        .unwrap_err();
    assert!(dir.discard("import-2").is_err());
    assert!(staged.exists());
    assert_eq!(previous(&dir).len(), 1);
    assert_eq!(dir.recover().unwrap(), Recovery::RolledForward);
    // A name is a folder in `work`, never a path out of it.
    for outside in ["..", "../previous", "", ".", "a/b"] {
        assert!(dir.discard(outside).is_err(), "{outside:?}");
    }
    // Nothing outside `work` was touched, now that no journal stops it.
    assert_eq!(previous(&dir).len(), 1);
    assert!(dir.active().exists());
}

#[test]
fn imports_left_by_a_crash_are_cleared_but_reports_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(&tmp.path().join("data"), "Homogenic");
    let backup = flutter_backup(tmp.path());
    // One was activated, one was quit at its preview, and one was stopped while it copied.
    let done = dir.import(&backup, "import-1").unwrap();
    dir.activate(&done.staging, None).unwrap();
    dir.import(&backup, "import-2").unwrap();
    std::fs::create_dir_all(dir.workspace("import-3")).unwrap();
    std::fs::write(dir.workspace("import-3").join("source.sqlite"), "half").unwrap();
    std::fs::create_dir_all(dir.workspace("restore-1")).unwrap();
    dir.clear_abandoned("import-").unwrap();
    assert!(
        dir.workspace("import-1")
            .join("import-report.json")
            .exists()
    );
    assert!(!dir.workspace("import-2").exists());
    assert!(!dir.workspace("import-3").exists());
    assert!(dir.workspace("restore-1").exists(), "not an import");
    // Nothing to clear, and nothing made.
    let fresh = DataDir::new(tmp.path().join("fresh"));
    fresh.clear_abandoned("import-").unwrap();
    assert!(!tmp.path().join("fresh").exists());
}

#[test]
fn a_swap_that_is_interrupted_ends_one_way_or_the_other_and_says_which() {
    for (stop, swapped) in [
        (None, true),
        // Nothing had moved: the old library is still in place.
        (Some(Failpoint::AfterJournal), false),
        // The old one had been moved aside, so finishing is the way to a complete library.
        (Some(Failpoint::AfterMovedAside), true),
        (Some(Failpoint::AfterStagedIn), true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = library(&tmp.path().join("data"), "Homogenic");
        let staged = dir
            .import(&flutter_backup(tmp.path()), "import-1")
            .unwrap()
            .staging;
        assert_eq!(dir.swap_in(&staged, stop).is_ok(), swapped, "{stop:?}");
        // Settled either way: the next start has nothing to recover, and what isn't used can go.
        assert_eq!(dir.recover().unwrap(), Recovery::NothingToDo, "{stop:?}");
        assert_eq!(titles(&dir) == ["Homogenic"], !swapped, "{stop:?}");
        dir.discard("import-1").unwrap();
    }
}
