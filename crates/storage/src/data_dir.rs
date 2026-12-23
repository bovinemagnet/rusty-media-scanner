//! The app's data directory: backup, restore validation and the activation journal (P1.5).

use std::path::{Path, PathBuf};

use std::io::Write;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, MAIN_DB, OpenFlags};

use crate::import::{REPORT, STAGING};
use crate::snapshot::{hash_file, immutable_uri, read_file};
use crate::{APPLICATION_ID, SCHEMA_VERSION};

use crate::{Cancel, Database, ImportReport, StorageError};

/// What a Rusty Media Scanner backup holds, read without writing to it.
#[derive(Debug, Clone)]
pub struct BackupInfo {
    pub schema_version: u32,
    pub sha256: String,
    pub media_items: u64,
}

/// A stage at which a test can stop `activate`, as a crash would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failpoint {
    AfterJournal,
    AfterMovedAside,
    AfterStagedIn,
}

/// What `recover` did with an activation it found unfinished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    NothingToDo,
    RolledBack,
    RolledForward,
}

/// Writes a consistent copy of the open database to `dest` (never overwriting), via a `.partial` file.
///
/// SQLite's online backup API copies the pages; the copy is then validated and compared table by
/// table, value and storage class, with the live database before it is renamed into place.
/// Controls for `backup_to_with`; the default is a plain `backup_to`.
#[derive(Debug, Default)]
pub struct BackupOptions {
    /// Test hook: SQLite's `max_page_count` for the destination, to make a full disk happen on demand.
    pub page_limit: Option<u32>,
    /// Looked at throughout. Once it says stop, the backup ends with `StorageError::Cancelled`.
    pub cancel: Cancel,
}

pub fn backup_to(conn: &Connection, dest: &Path) -> Result<BackupInfo, StorageError> {
    backup_to_with(conn, dest, &BackupOptions::default())
}

/// `backup_to` with options. Any failure removes the partial file, so nothing half-written is left.
pub fn backup_to_with(
    conn: &Connection,
    dest: &Path,
    options: &BackupOptions,
) -> Result<BackupInfo, StorageError> {
    if dest.exists() {
        return Err(StorageError::Exists(dest.to_path_buf()));
    }
    let partial = sibling(dest, ".partial");
    if partial.exists() {
        std::fs::remove_file(&partial)?;
    }
    let made = write_backup(conn, &partial, options);
    // Asked before the rename: after it there is a file, whatever else goes wrong.
    let made = options.cancel.or_stopped(made, StorageError::Cancelled);
    let written = made.and_then(|info| {
        std::fs::rename(&partial, dest)?;
        sync_dir(dest)?;
        Ok(info)
    });
    if written.is_err() {
        for leftover in [partial.clone(), sibling(&partial, "-journal")] {
            let _ = std::fs::remove_file(leftover);
        }
    }
    written.map_err(|e| {
        if e.is_disk_full() {
            StorageError::DiskFull
        } else {
            e
        }
    })
}

/// Copies the database to `partial` with SQLite's online backup, then validates and compares the copy.
fn write_backup(
    conn: &Connection,
    partial: &Path,
    options: &BackupOptions,
) -> Result<BackupInfo, StorageError> {
    {
        let mut dst = Connection::open(partial)?;
        if let Some(pages) = options.page_limit {
            let _: i64 = dst.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |r| {
                r.get(0)
            })?;
        }
        let copy = Backup::new_with_names(conn, MAIN_DB, &mut dst, MAIN_DB)?;
        while copy.step(100)? != StepResult::Done {
            if options.cancel.is_set() {
                return Err(StorageError::Cancelled);
            }
        }
    }
    let info = validate_backup_with(partial, &options.cancel)?;
    // A connection of its own, because the library's must never be interrupted. The app can't change
    // the library meanwhile, and a change from elsewhere would only fail the comparison.
    let mut both = Connection::open_with_flags(
        conn.path().unwrap_or_default(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    options.cancel.watch(&mut both)?;
    both.execute("ATTACH DATABASE ?1 AS bak", [immutable_uri(partial)])?;
    compare_with(&both, "bak")?;
    Ok(info)
}

/// Every table of `main` (with the migration ledger, without FTS5 shadow tables) must equal `other`'s.
fn compare_with(conn: &Connection, other: &str) -> Result<(), StorageError> {
    let names: Vec<String> = conn.prepare("SELECT name FROM main.sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name NOT GLOB 'media_items_fts*' ORDER BY name")?
        .query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for name in names {
        let columns: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info(?1)")?
            .query_map([&name], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let typed = columns
            .iter()
            .map(|c| format!("\"{c}\", typeof(\"{c}\")"))
            .collect::<Vec<_>>()
            .join(", ");
        let differing: i64 = conn.query_row(&format!(
            "SELECT (SELECT count(*) FROM (SELECT {typed} FROM main.\"{name}\" EXCEPT SELECT {typed} FROM {other}.\"{name}\"))
                  + (SELECT count(*) FROM (SELECT {typed} FROM {other}.\"{name}\" EXCEPT SELECT {typed} FROM main.\"{name}\"))
                  + abs((SELECT count(*) FROM main.\"{name}\") - (SELECT count(*) FROM {other}.\"{name}\"))"), [], |r| r.get(0))?;
        if differing != 0 {
            return Err(StorageError::InvalidBackup(format!(
                "the copy of {name} differs from the database"
            )));
        }
    }
    Ok(())
}

/// Checks a Rusty Media Scanner backup without writing to it (`immutable=1`).
pub fn validate_backup(path: &Path) -> Result<BackupInfo, StorageError> {
    validate_backup_with(path, &Cancel::default())
}

/// `validate_backup`, failing in one way or another once `cancel` says stop.
fn validate_backup_with(path: &Path, cancel: &Cancel) -> Result<BackupInfo, StorageError> {
    // `immutable=1` would ignore these, so a copied live database could validate with stale content.
    for suffix in ["-wal", "-journal"] {
        if std::fs::metadata(sibling(path, suffix)).is_ok_and(|m| m.len() > 0) {
            return Err(StorageError::InvalidBackup(format!(
                "a {suffix} file beside it holds changes not yet in the file"
            )));
        }
    }
    let file = hash_file(path, cancel)?;
    if !file.sqlite {
        return Err(StorageError::InvalidBackup("not an SQLite database".into()));
    }
    let mut conn = Connection::open_with_flags(
        immutable_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    cancel.watch(&mut conn)?;
    let invalid = |e: rusqlite::Error| StorageError::InvalidBackup(e.to_string());
    match conn
        .query_row("PRAGMA application_id", [], |r| r.get::<_, i32>(0))
        .map_err(invalid)?
    {
        APPLICATION_ID => {}
        0 => return Err(StorageError::NotRustDatabase),
        other => return Err(StorageError::ForeignApplication(other)),
    }
    let schema_version: u32 = conn
        .query_row(
            "SELECT coalesce(max(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )
        .map_err(invalid)?;
    if schema_version > SCHEMA_VERSION {
        return Err(StorageError::NewerSchema {
            found: schema_version,
            supported: SCHEMA_VERSION,
        });
    }
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(invalid)?;
    if integrity != "ok" {
        return Err(StorageError::InvalidBackup(integrity));
    }
    let media_items = conn
        .query_row("SELECT count(*) FROM media_items", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(invalid)? as u64;
    Ok(BackupInfo {
        schema_version,
        sha256: file.sha256,
        media_items,
    })
}

/// The app's data directory. Every path the storage layer moves is derived from it, so every
/// rename stays on one volume.
///
/// - `library.sqlite`: the active database.
/// - `work/<name>/`: one workspace per import or restore.
/// - `previous/`: each database replaced by an activation. Never deleted automatically.
/// - `activation.journal`: present only while an activation is in progress.
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> DataDir {
        DataDir { root: root.into() }
    }
    pub fn active(&self) -> PathBuf {
        self.root.join("library.sqlite")
    }
    /// A workspace for one import or restore, inside the data directory (so renames stay on one volume).
    pub fn workspace(&self, name: &str) -> PathBuf {
        self.root.join("work").join(name)
    }
    pub fn previous_dir(&self) -> PathBuf {
        self.root.join("previous")
    }
    /// Non-secret settings. Outside the database, so a restore leaves them alone (as in MyMediaScanner).
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    fn journal(&self) -> PathBuf {
        self.root.join("activation.journal")
    }

    /// The single startup entry point: finishes or undoes an interrupted activation, then opens.
    /// Without the recovery step, an activation stopped between its two renames would leave no
    /// active file, and opening would create an empty library in its place.
    pub fn open(&self) -> Result<Database, StorageError> {
        Ok(self.open_reporting()?.0)
    }

    /// `open`, and what recovery did first, so that the window can say so.
    pub fn open_reporting(&self) -> Result<(Database, Recovery), StorageError> {
        std::fs::create_dir_all(&self.root)?;
        let recovery = self.recover()?;
        Ok((Database::open(&self.active())?, recovery))
    }

    /// Whether there is a library here, or an interrupted activation that will become one. Creates
    /// nothing, so a first start can ask before it makes a library.
    pub fn has_library(&self) -> bool {
        self.active().exists() || self.journal().exists()
    }

    /// Finishes or undoes an unfinished activation, deciding only from the journal and which files exist.
    /// The database must be closed.
    pub fn recover(&self) -> Result<Recovery, StorageError> {
        let Ok(text) = std::fs::read_to_string(self.journal()) else {
            return Ok(Recovery::NothingToDo);
        };
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key))
                .map(PathBuf::from)
        };
        let (Some(staged), Some(previous)) = (field("staged="), field("previous=")) else {
            // `activate` syncs the whole journal before it moves anything, so a journal cut short
            // by a crash means nothing moved: drop it and keep the library as it is.
            std::fs::remove_file(self.journal())?;
            sync_dir(&self.journal())?;
            return Ok(Recovery::RolledBack);
        };
        let active = self.active();
        if active.exists() && staged.exists() && previous.exists() {
            return Err(StorageError::Activation("the active, staged and previous databases all exist; no activation leaves that state, so nothing was moved".into()));
        }
        let outcome = if active.exists() {
            // Either nothing moved yet (the staged file is still there) or the swap completed.
            if staged.exists() {
                Recovery::RolledBack
            } else {
                Recovery::RolledForward
            }
        } else if staged.exists() {
            std::fs::rename(&staged, &active)?;
            Recovery::RolledForward
        } else if previous.exists() {
            std::fs::rename(&previous, &active)?;
            Recovery::RolledBack
        } else {
            return Err(StorageError::Activation(
                "neither the staged nor the previous database exists".into(),
            ));
        };
        sync_dir(&active)?;
        std::fs::remove_file(self.journal())?;
        sync_dir(&active)?;
        Ok(outcome)
    }

    /// Imports a MyMediaScanner backup into a workspace, ready to activate.
    pub fn import(&self, backup: &Path, name: &str) -> Result<ImportReport, crate::ImportError> {
        self.import_with(backup, name, &crate::ImportOptions::default())
    }

    /// `import` with progress reports and cancellation.
    pub fn import_with(
        &self,
        backup: &Path,
        name: &str,
        options: &crate::ImportOptions,
    ) -> Result<ImportReport, crate::ImportError> {
        crate::import_snapshot_with(backup, &self.workspace(name), options)
    }

    /// Removes a workspace that won't be activated, and `work/` if that was the last one. Refused
    /// during an unfinished activation, which may still need the staged file.
    pub fn discard(&self, name: &str) -> Result<(), StorageError> {
        let mut parts = Path::new(name).components();
        if !matches!(parts.next(), Some(std::path::Component::Normal(_))) || parts.next().is_some()
        {
            return Err(StorageError::Activation(
                "a workspace is one folder inside the data directory's work folder".into(),
            ));
        }
        if self.journal().exists() {
            return Err(StorageError::Activation(
                "an earlier activation is unfinished; recover first".into(),
            ));
        }
        match std::fs::remove_dir_all(self.workspace(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        // Only an empty folder can be removed this way.
        let _ = std::fs::remove_dir(self.root.join("work"));
        Ok(())
    }

    /// Discards the workspaces named `prefix…` that a crash, or quitting at the preview, left behind:
    /// each may hold a whole library. A finished import's report stays.
    pub fn clear_abandoned(&self, prefix: &str) -> Result<(), StorageError> {
        let entries = match std::fs::read_dir(self.root.join("work")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let has = |file: &str| entry.path().join(file).exists();
            let finished = has(REPORT) && !has(STAGING) && !has(&format!("{STAGING}.partial"));
            if name.starts_with(prefix) && !finished {
                self.discard(&name)?;
            }
        }
        Ok(())
    }

    /// Validates a Rusty Media Scanner backup and stages a copy of it, ready to activate.
    /// The user's file is only read and copied; it is never opened for writing. The copy is a new
    /// file, so a write-protected backup doesn't make a write-protected library.
    pub fn stage_restore(&self, backup: &Path, name: &str) -> Result<PathBuf, StorageError> {
        self.stage_restore_with(backup, name, &Cancel::default())
    }

    /// `stage_restore`, stopping with `StorageError::Cancelled` when asked to.
    pub fn stage_restore_with(
        &self,
        backup: &Path,
        name: &str,
        cancel: &Cancel,
    ) -> Result<PathBuf, StorageError> {
        let staged = self.stage_unless_stopped(backup, name, cancel);
        cancel.or_stopped(staged, StorageError::Cancelled)
    }

    fn stage_unless_stopped(
        &self,
        backup: &Path,
        name: &str,
        cancel: &Cancel,
    ) -> Result<PathBuf, StorageError> {
        let info = validate_backup_with(backup, cancel)?;
        let workspace = self.workspace(name);
        std::fs::create_dir_all(&workspace).map_err(|e| match e.kind() {
            // The backup was read, so this is about the library's folder.
            std::io::ErrorKind::PermissionDenied => StorageError::ReadOnly(self.root.clone()),
            _ => e.into(),
        })?;
        let staged = workspace.join("restore.sqlite");
        if staged.exists() {
            return Err(StorageError::Exists(staged));
        }
        let copied = std::fs::File::create_new(&staged).and_then(|mut copy| {
            read_file(backup, cancel, |part| copy.write_all(part))?;
            copy.sync_all()
        });
        copied.map_err(|e| match StorageError::from(e) {
            e if e.is_disk_full() => StorageError::DiskFull,
            e => e,
        })?;
        if validate_backup_with(&staged, cancel)?.sha256 != info.sha256 {
            return Err(StorageError::InvalidBackup(
                "the backup changed while it was being copied".into(),
            ));
        }
        Ok(staged)
    }

    /// Swaps a staged database in, keeping the current one in `previous/`. The database must be closed.
    ///
    /// Stages: the journal is written and synced; the active file moves to `previous/`; the staged
    /// file is renamed in; the journal is removed. `recover` can finish or undo any stage.
    pub fn activate(
        &self,
        staged: &Path,
        failpoint: Option<Failpoint>,
    ) -> Result<(), StorageError> {
        let work = self.root.join("work");
        if !staged.starts_with(&work)
            || staged
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(StorageError::Activation(format!(
                "{} is not in this data directory's workspaces",
                staged.display()
            )));
        }
        if self.journal().exists() {
            return Err(StorageError::Activation(
                "an earlier activation is unfinished; recover first".into(),
            ));
        }
        let active = self.active();
        for file in [&active, &staged.to_path_buf()] {
            if sibling(file, "-journal").exists() || sibling(file, "-wal").exists() {
                return Err(StorageError::Activation(format!(
                    "{} has a journal beside it, so it is not closed cleanly",
                    file.display()
                )));
            }
        }
        validate_backup(staged)?;

        std::fs::create_dir_all(self.previous_dir())?;
        let previous = self.unused_previous_name();
        let mut journal = std::fs::File::create(self.journal())?;
        writeln!(
            journal,
            "staged={}\nprevious={}",
            staged.display(),
            previous.display()
        )?;
        journal.sync_all()?;
        sync_dir(&self.journal())?;
        stop_at(failpoint, Failpoint::AfterJournal)?;

        if active.exists() {
            std::fs::rename(&active, &previous)?;
            sync_dir(&active)?;
            sync_dir(&previous)?;
        }
        stop_at(failpoint, Failpoint::AfterMovedAside)?;

        std::fs::rename(staged, &active)?;
        sync_dir(&active)?;
        stop_at(failpoint, Failpoint::AfterStagedIn)?;

        std::fs::remove_file(self.journal())?;
        Ok(sync_dir(&active)?)
    }

    /// `activate`, settled at once if it is interrupted: recovery finishes or undoes it, as it would
    /// at the next start, so an error means that the old database is the one in place. Only if
    /// recovery fails too is that left open, with the journal kept for the next start.
    pub fn swap_in(&self, staged: &Path, failpoint: Option<Failpoint>) -> Result<(), StorageError> {
        match self.activate(staged, failpoint) {
            Err(e) if self.recover()? != Recovery::RolledForward => Err(e),
            _ => Ok(()),
        }
    }

    fn unused_previous_name(&self) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        (0..)
            .map(|n| {
                self.previous_dir().join(if n == 0 {
                    format!("library-{stamp}.sqlite")
                } else {
                    format!("library-{stamp}-{n}.sqlite")
                })
            })
            .find(|p| !p.exists())
            .expect("an unused name")
    }
}

fn stop_at(failpoint: Option<Failpoint>, here: Failpoint) -> Result<(), StorageError> {
    if failpoint == Some(here) {
        Err(StorageError::Interrupted(here))
    } else {
        Ok(())
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Makes a rename or removal in `path`'s directory durable by flushing the directory itself.
fn sync_dir(path: &Path) -> std::io::Result<()> {
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    #[cfg(windows)]
    {
        // A directory opens only with FILE_FLAG_BACKUP_SEMANTICS; FlushFileBuffers (`sync_all`)
        // needs write access to the handle.
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)?
            .sync_all()?;
    }
    Ok(())
}
