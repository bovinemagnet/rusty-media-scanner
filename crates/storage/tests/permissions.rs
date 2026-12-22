//! P1.5: permission failures stop with an error and change nothing.
//! Unix uses file modes; Windows uses the read-only attribute for files and a deny ACL (`icacls`) for folders.

use std::path::Path;

use scanner_storage::{DataDir, NewMediaItem, StorageError, backup_to, media_items};

fn item(title: &str) -> NewMediaItem {
    NewMediaItem {
        barcode: "5099749534728".into(),
        barcode_type: "ean13".into(),
        media_type: "music".into(),
        title: title.into(),
        ..Default::default()
    }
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

/// Makes a file or folder unwritable for the duration of a test and restores it, so the temp dir can be removed.
struct Unwritable<'a>(&'a Path);

impl<'a> Unwritable<'a> {
    fn set(path: &'a Path) -> Unwritable<'a> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if path.is_dir() { 0o555 } else { 0o444 };
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(windows)]
        if path.is_dir() {
            // Deny Everyone (S-1-1-0) adding files or folders here; the read-only attribute doesn't apply to folders.
            icacls(path, &["/deny", "*S-1-1-0:(WD,AD)"]);
        } else {
            let mut permissions = std::fs::metadata(path).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(path, permissions).unwrap();
        }
        Unwritable(path)
    }
}

impl Drop for Unwritable<'_> {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if self.0.is_dir() { 0o755 } else { 0o644 };
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(mode));
        }
        #[cfg(windows)]
        if self.0.is_dir() {
            icacls(self.0, &["/remove:d", "*S-1-1-0"]);
        } else if let Ok(metadata) = std::fs::metadata(self.0) {
            let mut permissions = metadata.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(self.0, permissions);
        }
    }
}

#[cfg(windows)]
fn icacls(path: &Path, args: &[&str]) {
    let out = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "icacls {args:?}: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_write_protected_library_is_refused_at_open_not_at_the_first_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let active = dir.active();
    {
        let _mode = Unwritable::set(&active);
        let result = dir.open().map(|db| db.close());
        assert!(
            matches!(result, Err(StorageError::ReadOnly(ref p)) if *p == dir.active()),
            "{result:?}"
        );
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
    let staged = dir
        .stage_restore(&tmp.path().join("other.backup"), "restore")
        .unwrap();
    {
        let _mode = Unwritable::set(tmp.path());
        let result = dir.activate(&staged, None);
        assert!(result.is_err(), "{result:?}");
    }
    assert!(staged.exists(), "the staged file stays for another try");
    assert!(!tmp.path().join("activation.journal").exists());
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}

#[test]
fn a_restore_into_a_read_only_data_directory_blames_the_folder_not_the_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let own = tmp.path().join("own");
    std::fs::create_dir(&own).unwrap();
    let source = library(&own, "Kind of Blue");
    let backup = tmp.path().join("mine.backup");
    let db = source.open().unwrap();
    let dest = backup.clone();
    db.call(move |c| backup_to(c, &dest).unwrap());
    db.close().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let dir = DataDir::new(&data);
    {
        let _mode = Unwritable::set(&data);
        let result = dir.stage_restore(&backup, "restore");
        assert!(
            matches!(result, Err(StorageError::ReadOnly(ref p)) if *p == data),
            "{result:?}"
        );
    }
    assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0);
}

#[test]
fn a_backup_into_a_read_only_folder_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    let folder = tmp.path().join("backups");
    std::fs::create_dir(&folder).unwrap();
    {
        let _mode = Unwritable::set(&folder);
        let db = dir.open().unwrap();
        let result = db.call({
            let dest = folder.join("library.backup");
            move |c| backup_to(c, &dest)
        });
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
        let _mode = Unwritable::set(tmp.path());
        let result = dir.open().map(|db| db.close());
        assert!(
            matches!(result, Err(StorageError::ReadOnly(ref p)) if p == tmp.path()),
            "{result:?}"
        );
    }
    assert_eq!(titles(&dir), ["Kind of Blue"]);
}

#[test]
fn a_damaged_library_in_a_read_only_folder_is_reported_as_damaged_not_read_only() {
    // Only SQLite's can't-write and can't-open errors point at the folder; a file that isn't a
    // database is a different problem, and naming the permissions would send the user the wrong way.
    let tmp = tempfile::tempdir().unwrap();
    let dir = library(tmp.path(), "Kind of Blue");
    std::fs::write(dir.active(), vec![0xAB; 8192]).unwrap();
    let _mode = Unwritable::set(tmp.path());
    let result = dir.open().map(|db| db.close());
    assert!(
        !matches!(result, Err(StorageError::ReadOnly(_))),
        "{result:?}"
    );
    assert!(
        matches!(result, Err(StorageError::Sqlite(ref e)) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase)),
        "{result:?}"
    );
}
