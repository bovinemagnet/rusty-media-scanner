use std::path::{Path, PathBuf};

use rusqlite::Connection;
use scanner_storage::{
    BackupOptions, DataDir, Failpoint, NewMediaItem, Recovery, StorageError, backup_to,
    backup_to_with, media_items, validate_backup,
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
