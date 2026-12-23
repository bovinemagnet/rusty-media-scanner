//! Read-only inspection of a Flutter (MyMediaScanner) database snapshot before import (P1.4 step 1–2).

use std::io::Read;
use std::path::Path;

use rusqlite::{Connection, ErrorCode, OpenFlags};
use sha2::{Digest, Sha256};

use crate::Cancel;

/// The Flutter schema versions this build can import.
pub const SUPPORTED_FLUTTER_SCHEMAS: std::ops::RangeInclusive<u32> = 26..=27;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSummary {
    pub name: String,
    pub rows: u64,
    /// Rows with `deleted = 1`, for tables that soft-delete.
    pub deleted: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct SnapshotReport {
    /// Flutter's `PRAGMA user_version` (26 or 27).
    pub flutter_schema: u32,
    /// SHA-256 of the file, lower-case hex, taken before it was opened.
    pub sha256: String,
    pub size_bytes: u64,
    /// Every expected table, in name order.
    pub tables: Vec<TableSummary>,
    /// Unknown tables and columns: reported, then left out of the import.
    pub warnings: Vec<String>,
}

impl SnapshotReport {
    pub fn table(&self, name: &str) -> Option<&TableSummary> {
        self.tables.iter().find(|t| t.name == name)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("not an SQLite database")]
    NotSqlite,
    #[error(
        "the copy is incomplete: {0} beside it holds changes not yet in the file. Make a backup with MyMediaScanner's Backup screen instead"
    )]
    Incomplete(String),
    #[error("the database is damaged: {0}")]
    Corrupt(String),
    #[error("this is a Rusty Media Scanner database, not a MyMediaScanner backup")]
    RustDatabase,
    #[error("the file belongs to another application (application id {0:#x})")]
    ForeignApplication(i32),
    #[error(
        "the backup uses MyMediaScanner schema {found}, newer than this build can import (up to 27)"
    )]
    NewerSchema { found: u32 },
    #[error(
        "the backup uses MyMediaScanner schema {found}; only 26 and 27 can be imported. Update MyMediaScanner and make a new backup"
    )]
    OlderSchema { found: u32 },
    #[error("not a MyMediaScanner database: {0}")]
    NotFlutter(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

impl SnapshotError {
    /// The error for the log file, without paths or anything read from the file. There is no
    /// catch-all, so a new variant has to decide.
    pub fn for_log(&self) -> String {
        match self {
            SnapshotError::Io(e) => format!("cannot read the file: {}", e.kind()),
            SnapshotError::Corrupt(_) => "the database is damaged".into(),
            SnapshotError::NotFlutter(_) => "not a MyMediaScanner database".into(),
            SnapshotError::Sqlite(e) => crate::schema::sqlite_for_log(e),
            SnapshotError::NotSqlite
            | SnapshotError::Incomplete(_)
            | SnapshotError::RustDatabase
            | SnapshotError::ForeignApplication(_)
            | SnapshotError::NewerSchema { .. }
            | SnapshotError::OlderSchema { .. } => self.to_string(),
        }
    }
}

/// Inspects a snapshot without writing to it: no journal, WAL or lock file is created.
///
/// Checks, in order: the SQLite header, that no non-empty `-wal` or `-journal` sits beside it
/// (`immutable=1` would ignore one), the application id, Flutter's schema version, SQLite's
/// integrity check, and that every table and column of schema 27 is present. Extra tables and
/// columns are reported as warnings so the import preview can show what will be left behind.
pub fn inspect_snapshot(path: &Path) -> Result<SnapshotReport, SnapshotError> {
    inspect_snapshot_with(path, &Cancel::default())
}

/// `inspect_snapshot`, failing in one way or another once `cancel` says stop.
pub(crate) fn inspect_snapshot_with(
    path: &Path,
    cancel: &Cancel,
) -> Result<SnapshotReport, SnapshotError> {
    let file = hash_file(path, cancel)?;
    if !file.sqlite {
        return Err(SnapshotError::NotSqlite);
    }
    for suffix in ["-wal", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if std::fs::metadata(&sidecar).is_ok_and(|m| m.len() > 0) {
            return Err(SnapshotError::Incomplete(format!("a {suffix} file")));
        }
    }

    let mut conn = open_immutable(path).map_err(corrupt)?;
    cancel.watch(&mut conn)?;
    let application_id: i32 = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(corrupt)?;
    match application_id {
        0 => {}
        crate::APPLICATION_ID => return Err(SnapshotError::RustDatabase),
        other => return Err(SnapshotError::ForeignApplication(other)),
    }
    let flutter_schema: u32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(corrupt)?;
    match flutter_schema {
        0 => {
            return Err(SnapshotError::NotFlutter(
                "it has no MyMediaScanner schema version".into(),
            ));
        }
        v if v > *SUPPORTED_FLUTTER_SCHEMAS.end() => {
            return Err(SnapshotError::NewerSchema { found: v });
        }
        v if v < *SUPPORTED_FLUTTER_SCHEMAS.start() => {
            return Err(SnapshotError::OlderSchema { found: v });
        }
        _ => {}
    }

    let problems: Vec<String> = conn
        .prepare("PRAGMA integrity_check")
        .and_then(|mut stmt| {
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<_, _>>()
        })
        .map_err(corrupt)?;
    if problems != ["ok"] {
        return Err(SnapshotError::Corrupt(
            problems.into_iter().take(5).collect::<Vec<_>>().join("; "),
        ));
    }

    let expected = Connection::open_in_memory()?;
    expected.execute_batch(crate::schema::FLUTTER_27_SQL)?;
    let (want, have) = (tables(&expected)?, tables(&conn)?);
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    for (name, columns) in &want {
        match have.iter().find(|(n, _)| n == name) {
            None => missing.push(name.clone()),
            Some((_, got)) => {
                missing.extend(
                    columns
                        .iter()
                        .filter(|c| !got.contains(c))
                        .map(|c| format!("{name}.{c}")),
                );
                warnings.extend(
                    got.iter()
                        .filter(|c| !columns.contains(c))
                        .map(|c| format!("unknown column {name}.{c} will not be imported")),
                );
            }
        }
    }
    warnings.extend(
        have.iter()
            .filter(|(n, _)| !want.iter().any(|(w, _)| w == n))
            .map(|(n, _)| format!("unknown table {n} will not be imported")),
    );
    if !missing.is_empty() {
        return Err(SnapshotError::NotFlutter(format!(
            "missing {}",
            missing.join(", ")
        )));
    }

    let mut summaries = Vec::new();
    for (name, columns) in want.iter().filter(|(n, _)| n != FTS_TABLE) {
        // `name` comes from our own schema, never from the snapshot, so quoting it is safe.
        let rows: u64 = conn
            .query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(corrupt)? as u64;
        let deleted = if columns.iter().any(|c| c == "deleted") {
            Some(
                conn.query_row(
                    &format!("SELECT count(*) FROM \"{name}\" WHERE deleted = 1"),
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(corrupt)? as u64,
            )
        } else {
            None
        };
        summaries.push(TableSummary {
            name: name.clone(),
            rows,
            deleted,
        });
    }
    Ok(SnapshotReport {
        flutter_schema,
        sha256: file.sha256,
        size_bytes: file.size,
        tables: summaries,
        warnings,
    })
}

pub(crate) const FTS_TABLE: &str = "media_items_fts";

/// User tables (including the FTS5 table, excluding its shadow tables) with their columns, by name.
pub(crate) fn tables(conn: &Connection) -> rusqlite::Result<Vec<(String, Vec<String>)>> {
    let names: Vec<String> = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name NOT GLOB 'media_items_fts_*' ORDER BY name")?
        .query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    names
        .into_iter()
        .map(|name| {
            let columns = conn
                .prepare("SELECT name FROM pragma_table_info(?1)")?
                .query_map([&name], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            Ok((name, columns))
        })
        .collect()
}

/// Opens with `immutable=1`: SQLite takes no locks and never writes a journal or WAL beside the file.
fn open_immutable(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        immutable_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// A `file:` URI for `path` with `mode=ro&immutable=1`, every unsafe byte percent-encoded.
pub(crate) fn immutable_uri(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut uri = String::from("file:");
    let text = absolute.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/._~-:".contains(&b) {
            uri.push(b as char)
        } else {
            uri.push_str(&format!("%{b:02X}"))
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    uri
}

/// SQLite's damaged-file errors become `Corrupt`; anything else stays an SQLite error.
fn corrupt(e: rusqlite::Error) -> SnapshotError {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            SnapshotError::Corrupt(e.to_string())
        }
        _ => SnapshotError::Sqlite(e),
    }
}

/// A file's checksum and size, and whether it starts as an SQLite database does.
pub(crate) struct HashedFile {
    pub sha256: String,
    pub size: u64,
    pub sqlite: bool,
}

pub(crate) fn hash_file(path: &Path, cancel: &Cancel) -> std::io::Result<HashedFile> {
    let (mut digest, mut size, mut sqlite) = (Sha256::new(), 0, false);
    read_file(path, cancel, |part| {
        if size == 0 {
            sqlite = part.len() >= 100 && part.starts_with(b"SQLite format 3\0");
        }
        size += part.len() as u64;
        digest.update(part);
        Ok(())
    })?;
    Ok(HashedFile {
        sha256: digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        size,
        sqlite,
    })
}

/// Reads a file in parts, so that a large one takes little memory and can be stopped between them.
pub(crate) fn read_file(
    path: &Path,
    cancel: &Cancel,
    mut each: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    const PART: u64 = 256 * 1024;
    let mut file = std::fs::File::open(path)?;
    let mut part = Vec::with_capacity(PART as usize);
    loop {
        if cancel.is_set() {
            return Err(std::io::Error::other("stopped as asked"));
        }
        part.clear();
        if (&mut file).take(PART).read_to_end(&mut part)? == 0 {
            return Ok(());
        }
        each(&part)?;
    }
}
