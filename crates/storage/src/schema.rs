//! The Rust database's own schema and migration ledger, separate from Flutter's `user_version`.

use std::path::Path;

use rusqlite::Connection;

use crate::Cancel;

/// `PRAGMA application_id` of a Rusty Media Scanner database ("RMS1"). Flutter's databases use 0.
pub const APPLICATION_ID: i32 = 0x524D_5331;
/// The newest Rust schema version this build can open.
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "not a Rusty Media Scanner database (it has tables but no application id); import it instead"
    )]
    NotRustDatabase,
    #[error("the file belongs to another application (application id {0:#x})")]
    ForeignApplication(i32),
    #[error("the database uses schema {found}, newer than this build supports ({supported})")]
    NewerSchema { found: u32, supported: u32 },
    #[error("could not start the database worker: {0}")]
    Worker(String),
    #[error("not a usable Rusty Media Scanner backup: {0}")]
    InvalidBackup(String),
    #[error("{0} already exists and is never overwritten")]
    Exists(std::path::PathBuf),
    #[error("the disk is full; nothing was written")]
    DiskFull,
    #[error("{0} can't be written (check its permissions); it was not opened")]
    ReadOnly(std::path::PathBuf),
    #[error("stopped as asked; nothing was changed")]
    Cancelled,
    #[error("activation refused: {0}")]
    Activation(String),
    #[error("activation stopped at {0:?} (test failpoint)")]
    Interrupted(crate::Failpoint),
    #[error("the settings file is from a newer version (settings version {0})")]
    NewerSettings(u32),
    #[error("the settings file can't be read: {0}")]
    InvalidSettings(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl StorageError {
    /// The error for the log file. The full message is for the window: SQLite quotes search text,
    /// values and statements in it, and other variants hold paths, so only codes and fixed words are
    /// kept here. There is no catch-all, so a new variant has to decide.
    pub fn for_log(&self) -> String {
        match self {
            StorageError::Sqlite(e) => sqlite_for_log(e),
            StorageError::Worker(_) => "the database worker failed".into(),
            StorageError::InvalidBackup(_) => "not a usable backup".into(),
            StorageError::Exists(_) => "the file already exists".into(),
            StorageError::ReadOnly(_) => "the folder can't be written".into(),
            StorageError::Activation(_) => "activation refused".into(),
            StorageError::InvalidSettings(_) => "the settings file can't be read".into(),
            StorageError::Io(e) => format!("input/output error: {}", e.kind()),
            StorageError::NotRustDatabase
            | StorageError::ForeignApplication(_)
            | StorageError::NewerSchema { .. }
            | StorageError::DiskFull
            | StorageError::Cancelled
            | StorageError::Interrupted(_)
            | StorageError::NewerSettings(_) => self.to_string(),
        }
    }

    /// SQLite's SQLITE_FULL or the operating system's "no space left on device".
    pub fn is_disk_full(&self) -> bool {
        match self {
            StorageError::DiskFull => true,
            StorageError::Sqlite(s) => s.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull),
            StorageError::Io(io) => io.kind() == std::io::ErrorKind::StorageFull,
            _ => false,
        }
    }

    /// SQLite found the file itself damaged, so only another copy of the library helps.
    pub fn is_damaged(&self) -> bool {
        matches!(self, StorageError::Sqlite(e) if matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        ))
    }
}

/// An SQLite error for the log: its code only, because the message can quote values, search text
/// and whole statements.
pub(crate) fn sqlite_for_log(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(e, _) | rusqlite::Error::SqlInputError { error: e, .. } => {
            format!(
                "SQLite error {} ({})",
                e.extended_code,
                rusqlite::ffi::code_to_str(e.extended_code)
            )
        }
        _ => "SQLite: a value or statement wasn't accepted".into(),
    }
}

/// Migrations in order: (version, name, SQL). Each runs once, recorded in `schema_migrations`.
/// MyMediaScanner schema 27, which is also Rust schema 1; the snapshot inspector compares against it.
pub(crate) const FLUTTER_27_SQL: &str = include_str!("../migrations/0001_initial.sql");

const MIGRATIONS: &[(u32, &str, &str)] = &[
    (
        1,
        "initial: MyMediaScanner schema 27 tables",
        FLUTTER_27_SQL,
    ),
    (
        2,
        "one full-text update trigger, so edits stay searchable; index refilled",
        include_str!("../migrations/0002_fts_update_trigger.sql"),
    ),
];

/// Opens (creating if needed) a Rusty Media Scanner database and applies pending migrations.
///
/// Anything else is refused before a single write: a Flutter database (application id 0 with
/// tables) goes through the importer, never an in-place conversion.
pub fn open(path: &Path) -> Result<Connection, StorageError> {
    open_with(path, &Cancel::default())
}

/// `open`, with statements that fail once `cancel` says stop. Migrations are undone then.
pub(crate) fn open_with(path: &Path, cancel: &Cancel) -> Result<Connection, StorageError> {
    // A writable file in a read-only folder fails on the first write, because SQLite can't create its
    // journal. SQLite reports that differently per platform (READONLY_DIRECTORY on macOS, CANTOPEN on
    // Windows), so after one of those errors check the folder itself. Other errors (a damaged file)
    // are reported as they are, even in a read-only folder.
    open_checked(path, cancel).map_err(|e| match (&e, path.parent()) {
        (StorageError::Sqlite(s), Some(dir))
            if matches!(
                s.sqlite_error_code(),
                Some(rusqlite::ErrorCode::ReadOnly | rusqlite::ErrorCode::CannotOpen)
            ) && !folder_is_writable(dir) =>
        {
            StorageError::ReadOnly(dir.to_path_buf())
        }
        _ => e,
    })
}

/// Whether a file can be created in `dir`. Only used after a failure, so a normal open writes nothing extra.
fn folder_is_writable(dir: &Path) -> bool {
    let probe = dir.join(".rms-write-check");
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
    }
}

fn open_checked(path: &Path, cancel: &Cancel) -> Result<Connection, StorageError> {
    let mut conn = Connection::open(path)?;
    cancel.watch(&mut conn)?;
    let application_id: i32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let objects: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
    match application_id {
        APPLICATION_ID => {}
        0 if objects == 0 => {}
        0 => return Err(StorageError::NotRustDatabase),
        other => return Err(StorageError::ForeignApplication(other)),
    }
    // SQLite opens a write-protected file read-only without saying so; refuse it here with the path.
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Err(StorageError::ReadOnly(path.to_path_buf()));
    }
    // As in Flutter (Drift sets no pragmas): foreign keys unenforced, rollback journal.
    conn.pragma_update(None, "foreign_keys", false)?;
    let _: String = conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))?;

    let tx = conn.transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)")?;
    let current: u32 = tx.query_row(
        "SELECT coalesce(max(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    if current > SCHEMA_VERSION {
        return Err(StorageError::NewerSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    for &(version, name, sql) in MIGRATIONS.iter().filter(|m| m.0 > current) {
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            (version, name, now_ms()),
        )?;
    }
    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(conn)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn only_a_file_sqlite_calls_damaged_is_damaged() {
        let sqlite = |code| {
            StorageError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        assert!(sqlite(rusqlite::ffi::SQLITE_CORRUPT).is_damaged());
        assert!(sqlite(rusqlite::ffi::SQLITE_NOTADB).is_damaged());
        // Another program has it open, or a newer version made it: replacing it isn't the answer.
        assert!(!sqlite(rusqlite::ffi::SQLITE_BUSY).is_damaged());
        assert!(!StorageError::NotRustDatabase.is_damaged());
    }

    #[test]
    fn sqlite_and_operating_system_disk_full_errors_are_both_disk_full() {
        let sqlite = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            None,
        );
        assert!(StorageError::Sqlite(sqlite).is_disk_full());
        assert!(
            StorageError::Io(std::io::Error::from(std::io::ErrorKind::StorageFull)).is_disk_full()
        );
        assert!(
            !StorageError::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                .is_disk_full()
        );
        let readonly = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY),
            None,
        );
        assert!(!StorageError::Sqlite(readonly).is_disk_full());
    }
}
