//! P1.5: permission failures stop with an error and change nothing. Unix only (file modes).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use scanner_storage::{DataDir, NewMediaItem, StorageError, backup_to, media_items};

fn item(title: &str) -> NewMediaItem {
    NewMediaItem { barcode: "5099749534728".into(), barcode_type: "ean13".into(), media_type: "music".into(), title: title.into(), ..Default::default() }
}

fn library(root: &Path, title: &'static str) -> DataDir {
    let dir = DataDir::new(root);
    let db = dir.open().unwrap();
    db.call(move |c| media_items::add(c, &item(title), 1).unwrap());
    db.close().unwrap();
    dir
}

fn titles(dir: &DataDir) -> Vec<String> {
    let db = dir.open().unwrap();
    let titles = db.call(|c| media_items::list(c).unwrap().into_iter().map(|r| r.title).collect());
    db.close().unwrap();
    titles
}

/// Sets a mode for the duration of a test and puts 0o755/0o644 back, so the temp dir can be removed.
struct Mode<'a>(&'a Path);
impl<'a> Mode<'a> {
    fn set(path: &'a Path, mode: u32) -> Mode<'a> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        Mode(path)
    }
}
impl Drop for Mode<'_> {
    fn drop(&mut self) {
        let mode = if self.0.is_dir() { 0o755 } else { 0o644 };
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(mode));
    }
}

#[test]
fn a_write_protected_library_is_refused_at_open_not_at_the_first_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let active = dir.active();
    {
        let _mode = Mode::set(&active, 0o444);
        let result = dir.open().map(|db| db.close());
        assert!(matches!(result, Err(StorageError::ReadOnly(ref p)) if *p == dir.active()), "{result:?}");
    }
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}

#[test]
fn a_read_only_data_directory_fails_activation_and_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let source = DataDir::new(tmp.path().join("other"));
    let db = source.open().unwrap();
    db.call(|c| media_items::add(c, &item("Blue Train"), 1).unwrap());
    let dest = tmp.path().join("other.backup");
    db.call(move |c| backup_to(c, &dest).unwrap());
    db.close().unwrap();
    let staged = dir.stage_restore(&tmp.path().join("other.backup"), "restore").unwrap();
    {
        let _mode = Mode::set(tmp.path(), 0o555);
        let result = dir.activate(&staged, None);
        assert!(result.is_err(), "{result:?}");
    }
    assert!(staged.exists(), "the staged file stays for another try");
    assert!(!tmp.path().join("activation.journal").exists());
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}

#[test]
fn a_backup_into_a_read_only_folder_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let folder = tmp.path().join("backups");
    std::fs::create_dir(&folder).unwrap();
    {
        let _mode = Mode::set(&folder, 0o555);
        let db = dir.open().unwrap();
        let result = db.call({ let dest = folder.join("library.backup"); move |c| backup_to(c, &dest) });
        db.close().unwrap();
        assert!(result.is_err(), "{result:?}");
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}

#[test]
fn a_read_only_data_directory_is_refused_at_open_not_at_the_first_change() {
    // The library file is writable, but SQLite can't create its rollback journal beside it.
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    {
        let _mode = Mode::set(tmp.path(), 0o555);
        let result = dir.open().map(|db| db.close());
        assert!(matches!(result, Err(StorageError::ReadOnly(ref p)) if p == tmp.path()), "{result:?}");
    }
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}
