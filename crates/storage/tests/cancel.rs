//! Stopping an import or a restore part-way (PRD N06; decision record 0005, item 21). Nothing here
//! is timed: `tests/performance/measure.py` does that.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use scanner_storage::{
    Cancel, DataDir, ImportError, ImportOptions, StorageError, preview_import_with,
    preview_restore_with,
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

/// Four times the items take four times the work, so the looks have to grow too, or the wait for the
/// next one would.
#[test]
fn a_larger_library_is_looked_up_from_more_often() {
    let looks = |items| {
        let tmp = tempfile::tempdir().unwrap();
        make_library::make(items, tmp.path());
        let data = DataDir::new(tmp.path().join("data"));
        let count = |job: &dyn Fn(&Cancel)| {
            let (never, looks) = stop_after(usize::MAX);
            job(&never);
            data.discard("job").unwrap();
            looks.load(Ordering::SeqCst)
        };
        let (flutter, own) = (
            tmp.path().join("import.sqlite"),
            tmp.path().join("restore.sqlite"),
        );
        [
            count(&|cancel| drop(import(&data, &flutter, cancel).unwrap())),
            count(&|cancel| {
                data.stage_restore_with(&own, "job", cancel).unwrap();
            }),
            // Bringing schema 1 up to date refills the full-text index.
            count(&|cancel| {
                let staged = data.stage_restore(&own, "job").unwrap();
                preview_restore_with(&staged, cancel).unwrap();
            }),
        ]
    };
    let (small, large) = (looks(200), looks(800));
    for ix in 0..small.len() {
        assert!(large[ix] >= 2 * small[ix].max(1), "{small:?} {large:?}");
    }
}
