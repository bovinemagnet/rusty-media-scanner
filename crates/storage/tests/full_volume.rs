//! A really full volume (the owner's Phase 1 exit item): a 4 MB HFS+ disk image, mounted with
//! `hdiutil` (no root needed), filled by a filler file and then shrunk to leave a set amount free.
//! macOS only; the page-limit tests in `import.rs` and `recovery.rs` cover the same paths elsewhere.
#![cfg(target_os = "macos")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use scanner_storage::{
    DataDir, ImportError, StorageError, backup_to, import_snapshot, media_items,
};

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

/// A mounted 4 MB disk image, detached on drop.
struct Volume {
    _dir: tempfile::TempDir,
    mount: PathBuf,
}

impl Volume {
    fn new() -> Volume {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("volume.dmg");
        let mount = dir.path().join("mnt");
        std::fs::create_dir(&mount).unwrap();
        run(Command::new("hdiutil")
            .args([
                "create", "-size", "4m", "-fs", "HFS+", "-volname", "rmsfull", "-layout", "NONE",
            ])
            .arg(&image));
        run(Command::new("hdiutil")
            .arg("attach")
            .arg(&image)
            .arg("-mountpoint")
            .arg(&mount)
            .args(["-nobrowse", "-noverify", "-noautofsck"]));
        Volume { _dir: dir, mount }
    }

    /// Fills the volume, then shrinks the filler so that about `bytes` are free.
    fn leave_free(&self, bytes: u64) {
        let filler = self.mount.join("filler");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&filler)
            .unwrap();
        let chunk = vec![0u8; 16 * 1024];
        while file.write_all(&chunk).is_ok() {}
        let len = file.metadata().unwrap().len();
        file.set_len(len.saturating_sub(bytes)).unwrap();
        file.sync_all().unwrap();
    }

    fn make_room(&self) {
        std::fs::remove_file(self.mount.join("filler")).unwrap();
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        let _ = Command::new("hdiutil")
            .arg("detach")
            .arg(&self.mount)
            .arg("-force")
            .output();
    }
}

fn run(command: &mut Command) {
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn backup(dir: &Path) -> PathBuf {
    let path = dir.join("backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &path).unwrap();
    path
}

fn nothing_staged(workspace: &Path) {
    for name in [
        "staging.sqlite",
        "staging.sqlite.partial",
        "staging.sqlite.partial-journal",
    ] {
        assert!(!workspace.join(name).exists(), "{name} left behind");
    }
}

#[test]
fn an_import_onto_a_full_volume_stops_with_disk_full_and_leaves_nothing_half_built() {
    let outside = tempfile::tempdir().unwrap();
    let source = backup(outside.path());
    // 1. Room for the 256 KB copy of the backup but not for the staging database.
    // 2. Not even room for the copy.
    for free in [400 * 1024, 64 * 1024] {
        let volume = Volume::new();
        let workspace = volume.mount.join("work/migration");
        volume.leave_free(free);
        let result = import_snapshot(&source, &workspace);
        assert!(
            matches!(result, Err(ImportError::DiskFull)),
            "{free} bytes free: {result:?}"
        );
        nothing_staged(&workspace);
        assert!(
            !workspace.join("source.sqlite").exists(),
            "the copy of the backup is removed too: it is the largest file"
        );
        volume.make_room();
        import_snapshot(&source, &workspace).unwrap();
    }
}

#[test]
fn a_backup_onto_a_full_volume_stops_with_disk_full_and_the_library_is_unchanged() {
    let volume = Volume::new();
    let dir = DataDir::new(volume.mount.join("data"));
    let db = dir.open().unwrap();
    for n in 0..200 {
        db.call(move |c| {
            media_items::add(
                c,
                &scanner_storage::NewMediaItem {
                    title: format!("Item {n}"),
                    media_type: "film".into(),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
        });
    }
    volume.leave_free(32 * 1024);
    let dest = volume.mount.join("library.backup");
    let d = dest.clone();
    let result = db.call(move |c| backup_to(c, &d));
    assert!(matches!(result, Err(StorageError::DiskFull)), "{result:?}");
    assert!(!dest.exists() && !volume.mount.join("library.backup.partial").exists());
    assert_eq!(db.call(|c| media_items::list(c).unwrap().len()), 200);
    db.close().unwrap();
    volume.make_room();
    let db = dir.open().unwrap();
    db.call(move |c| backup_to(c, &dest)).unwrap();
    db.close().unwrap();
}

#[test]
fn a_restore_onto_a_full_volume_stops_with_disk_full_and_the_library_is_unchanged() {
    let outside = tempfile::tempdir().unwrap();
    let backup = outside.path().join("library.backup");
    let volume = Volume::new();
    let dir = DataDir::new(volume.mount.join("data"));
    let db = dir.open().unwrap();
    let b = backup.clone();
    db.call(move |c| backup_to(c, &b)).unwrap();
    db.close().unwrap();
    volume.leave_free(32 * 1024);
    let result = dir.stage_restore(&backup, "restore");
    assert!(matches!(result, Err(StorageError::DiskFull)), "{result:?}");
    dir.discard("restore").unwrap();
    volume.make_room();
    dir.open().unwrap().close().unwrap();
}
