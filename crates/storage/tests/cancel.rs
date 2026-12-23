//! Stopping an import, a restore or a backup part-way (PRD N06; decision record 0005, items 21
//! and 22). Nothing here is timed: `tests/performance/measure.py` does that.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use scanner_storage::{
    BackupOptions, Cancel, DataDir, Database, ImportError, ImportOptions, StorageError, backup_to,
    backup_to_with, preview_import_with, preview_restore_with, validate_backup,
};

#[allow(dead_code)]
#[path = "../examples/make_library.rs"]
mod make_library;

/// Says stop from the look after `after` others, and counts the looks.
fn stop_after(after: usize) -> (Cancel, Arc<AtomicUsize>) {
    let looks = Arc::new(AtomicUsize::new(0));
    let seen = looks.clone();
    let stop = move || seen.fetch_add(1, Ordering::SeqCst) >= after;
    (Cancel::when(stop), looks)
}

fn import(data: &DataDir, backup: &Path, cancel: &Cancel) -> Result<PathBuf, ImportError> {
    let options = ImportOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let staging = data.import_with(backup, "job", &options)?.staging;
    preview_import_with(&staging, None, cancel)?;
    Ok(staging)
}

fn restore(data: &DataDir, backup: &Path, cancel: &Cancel) -> Result<PathBuf, StorageError> {
    let staged = data.stage_restore_with(backup, "job", cancel)?;
    preview_restore_with(&staged, cancel)?;
    Ok(staged)
}

/// On the library's own thread, as the window does it.
fn backup(library: &Database, to: &Path, cancel: &Cancel) -> Result<(), StorageError> {
    let options = BackupOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let to = to.to_path_buf();
    library.call(move |conn| backup_to_with(conn, &to, &options).map(drop))
}

/// Runs `job` through, then stops it at twenty points spread over its looks. It has to say that it
/// was stopped every time, and leave a workspace that can be discarded.
fn stops_anywhere(data: &DataDir, job: impl Fn(&Cancel) -> Result<bool, String>) {
    let (never, looks) = stop_after(usize::MAX);
    assert_eq!(job(&never), Ok(true));
    data.discard("job").unwrap();
    let looks = looks.load(Ordering::SeqCst);
    assert!(looks >= 40, "only {looks} looks");
    for ix in 0..20 {
        let after = looks * ix / 20;
        let (cancel, _) = stop_after(after);
        assert_eq!(job(&cancel), Ok(false), "after {after} of {looks} looks");
        data.discard("job").unwrap();
    }
}

#[test]
fn an_import_stops_wherever_it_is_and_never_calls_the_backup_damaged() {
    let tmp = tempfile::tempdir().unwrap();
    make_library::make(300, tmp.path());
    let backup = tmp.path().join("import.sqlite");
    let before = std::fs::read(&backup).unwrap();
    let data = DataDir::new(tmp.path().join("data"));
    stops_anywhere(&data, |cancel| match import(&data, &backup, cancel) {
        Ok(_) => Ok(true),
        Err(ImportError::Cancelled | ImportError::Storage(StorageError::Cancelled)) => Ok(false),
        Err(e) => Err(format!("{e:?}")),
    });
    assert!(before == std::fs::read(&backup).unwrap(), "it was written");
}

#[test]
fn a_restore_stops_wherever_it_is_and_never_calls_the_backup_damaged() {
    let tmp = tempfile::tempdir().unwrap();
    make_library::make(300, tmp.path());
    let backup = tmp.path().join("restore.sqlite");
    let before = std::fs::read(&backup).unwrap();
    let data = DataDir::new(tmp.path().join("data"));
    stops_anywhere(&data, |cancel| match restore(&data, &backup, cancel) {
        Ok(_) => Ok(true),
        Err(StorageError::Cancelled) => Ok(false),
        Err(e) => Err(format!("{e:?}")),
    });
    assert!(before == std::fs::read(&backup).unwrap(), "it was written");
}

#[test]
fn a_preview_stops_between_one_ripped_file_and_the_next() {
    let tmp = tempfile::tempdir().unwrap();
    let backup = tmp.path().join("backup.sqlite");
    let fixture = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";
    std::fs::copy(fixture, &backup).unwrap();
    let data = DataDir::new(tmp.path().join("data"));
    let staging = data.import(&backup, "job").unwrap().staging;
    let (never, looks) = stop_after(usize::MAX);
    preview_import_with(&staging, None, &never).unwrap();
    let looks = looks.load(Ordering::SeqCst);
    assert!(looks > 1, "the fixture has several ripped files");
    let (last, _) = stop_after(looks - 1);
    assert!(matches!(
        preview_import_with(&staging, None, &last),
        Err(StorageError::Cancelled)
    ));
}

#[test]
fn a_backup_stops_wherever_it_is_and_the_library_carries_on() {
    let tmp = tempfile::tempdir().unwrap();
    make_library::make(300, tmp.path());
    let library = DataDir::new(tmp.path()).open().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let to = elsewhere.path().join("mine.sqlite");
    let left = || std::fs::read_dir(elsewhere.path()).unwrap().count();
    let (never, looks) = stop_after(usize::MAX);
    backup(&library, &to, &never).unwrap();
    std::fs::remove_file(&to).unwrap();
    let looks = looks.load(Ordering::SeqCst);
    assert!(looks >= 40, "only {looks} looks");
    // The last look too: by then the copy is whole and checked, and still isn't kept.
    for after in (0..20).map(|ix| looks * ix / 20).chain([looks - 1]) {
        let (cancel, _) = stop_after(after);
        let stopped = backup(&library, &to, &cancel);
        assert!(
            matches!(stopped, Err(StorageError::Cancelled)),
            "after {after} of {looks} looks: {stopped:?}"
        );
        assert_eq!(left(), 0, "after {after} of {looks} looks");
    }
    // The flag stays set, so a change would fail if the library's connection still looked at it.
    library
        .call(|conn| {
            conn.execute(
                "UPDATE media_items SET title = upper(title), updated_at = updated_at + 1",
                [],
            )
        })
        .unwrap();
    let dest = to.clone();
    library.call(move |conn| backup_to(conn, &dest)).unwrap();
    assert_eq!(validate_backup(&to).unwrap().media_items, 300);
    library.close().unwrap();
}

/// The looks taken by `job`, whatever comes of it.
fn looks_of(data: &DataDir, job: impl FnOnce(&Cancel)) -> usize {
    let (never, looks) = stop_after(usize::MAX);
    job(&never);
    data.discard("job").unwrap();
    looks.load(Ordering::SeqCst)
}

#[test]
fn a_restore_checks_its_own_copy_under_the_same_flag() {
    let tmp = tempfile::tempdir().unwrap();
    make_library::make(50, tmp.path());
    let backup = tmp.path().join("restore.sqlite");
    let size = std::fs::metadata(&backup).unwrap().len();
    let data = DataDir::new(tmp.path().join("data"));
    let copy = data.workspace("job").join("restore.sqlite");
    // Asked to stop once the copy is whole, one look later: the copying itself takes the first.
    let whole = AtomicUsize::new(0);
    let cancel = Cancel::when(move || {
        std::fs::metadata(&copy).is_ok_and(|m| m.len() == size)
            && whole.fetch_add(1, Ordering::SeqCst) > 0
    });
    assert!(matches!(
        data.stage_restore_with(&backup, "job", &cancel),
        Err(StorageError::Cancelled)
    ));
}

/// The library that `make_library` made there.
fn data_of(tmp: &tempfile::TempDir) -> DataDir {
    DataDir::new(tmp.path())
}

/// Four times the items take four times the work, so the looks have to grow too, or the wait for the
/// next one would. Each stage counts by itself: a sum would hide one that never looks.
#[test]
fn the_flag_is_looked_at_more_often_in_a_larger_library() {
    let stages = |items| {
        let tmp = tempfile::tempdir().unwrap();
        make_library::make(items, tmp.path());
        let data = DataDir::new(tmp.path().join("data"));
        let (flutter, own, junk) = (
            tmp.path().join("import.sqlite"),
            tmp.path().join("restore.sqlite"),
            tmp.path().join("junk"),
        );
        // Not a database, so it is read through once and then refused.
        let size = std::fs::metadata(&flutter).unwrap().len();
        std::fs::write(&junk, vec![0; size as usize]).unwrap();
        let reading = looks_of(&data, |cancel| {
            assert!(import(&data, &junk, cancel).is_err())
        });

        let (cancel, looks) = stop_after(usize::MAX);
        let after = std::cell::RefCell::new(Vec::new());
        let progress = |_, _| after.borrow_mut().push(looks.load(Ordering::SeqCst));
        let options = ImportOptions {
            cancel,
            progress: Some(&progress),
            ..Default::default()
        };
        let staging = data.import_with(&flutter, "job", &options).unwrap().staging;
        let imported = looks.load(Ordering::SeqCst);
        let after = after.into_inner();
        let (first, last) = (after[0], after[after.len() - 1]);
        let (cancel, looks) = stop_after(usize::MAX);
        preview_import_with(&staging, None, &cancel).unwrap();
        data.discard("job").unwrap();

        // The copy has its size once it is written, and is checked and then compared after that. A
        // restore checks twice and reads once more, which gives the check by itself.
        let library = data_of(&tmp).open().unwrap();
        let saved = tmp.path().join("saved.sqlite");
        let size = std::fs::metadata(data_of(&tmp).active()).unwrap().len();
        // The looks before the copy was written, and those after.
        let count = |refused: bool| {
            let partial = tmp.path().join("saved.sqlite.partial");
            let looks = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
            let seen = looks.clone();
            let cancel = Cancel::when(move || {
                let written = std::fs::metadata(&partial).is_ok_and(|m| m.len() == size);
                seen[usize::from(written)].fetch_add(1, Ordering::SeqCst);
                false
            });
            assert_eq!(backup(&library, &saved, &cancel).is_err(), refused);
            [0, 1].map(|ix| looks[ix].load(Ordering::SeqCst))
        };
        let [copying, checked_and_compared] = count(false);
        let checking = looks_of(&data, |cancel| {
            data.stage_restore_with(&saved, "job", cancel).unwrap();
        });
        let checking = (checking - size.div_ceil(256 * 1024) as usize) / 2;
        // With another application's number the check refuses the copy once it has read it.
        std::fs::remove_file(&saved).unwrap();
        library
            .call(|conn| conn.execute_batch("PRAGMA application_id = 7"))
            .unwrap();
        let [_, reading_the_copy] = count(true);
        library.close().unwrap();
        [
            ("copying a backup", copying),
            ("reading the copy", reading_the_copy),
            ("comparing it", checked_and_compared - checking),
            ("reading a file", reading),
            // The backup and its copy are read three times before the first table.
            ("inspecting", first - 3 * reading),
            ("copying the tables", last - first),
            ("comparing them", imported - last - reading),
            ("previewing", looks.load(Ordering::SeqCst)),
            (
                "bringing schema 1 up to date",
                looks_of(&data, |cancel| {
                    let staged = data.stage_restore(&own, "job").unwrap();
                    preview_restore_with(&staged, cancel).unwrap();
                }),
            ),
        ]
    };
    for ((stage, small), (_, large)) in stages(200).into_iter().zip(stages(800)) {
        assert!(large >= 2 * small.max(1), "{stage}: {small}, then {large}");
    }
}
