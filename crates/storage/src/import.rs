//! Staging import of a Flutter (MyMediaScanner) backup into a new Rust database (P1.4, steps 1–4).

use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::snapshot::{
    FTS_TABLE, hash_file, immutable_uri, inspect_snapshot_with, read_file, tables,
};
use crate::{Cancel, SnapshotError, SnapshotReport, StorageError};

/// File names inside a migration workspace.
pub const SOURCE_COPY: &str = "source.sqlite";
pub const STAGING: &str = "staging.sqlite";
pub const REPORT: &str = "import-report.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedTable {
    pub name: String,
    pub rows: u64,
}

#[derive(Debug, Clone)]
pub struct ImportReport {
    /// The inspection of the backup, including its checksum.
    pub snapshot: SnapshotReport,
    /// The finished staging database.
    pub staging: PathBuf,
    /// Rows copied, per table, in name order; each matched the source value for value.
    pub tables: Vec<CopiedTable>,
    /// Rows whose reference has no parent. Flutter doesn't enforce foreign keys, so these are reported, not fixed.
    pub relationship_warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error("a staging database already exists at {0}")]
    StagingExists(PathBuf),
    #[error("the backup changed while it was being copied")]
    SourceChanged,
    #[error(
        "table {table}: {missing} source rows are missing from the staging copy and {extra} rows differ or are extra"
    )]
    Mismatch {
        table: String,
        missing: u64,
        extra: u64,
    },
    #[error("the disk is full; the import stopped and nothing was kept")]
    DiskFull,
    #[error("the import was cancelled; nothing was kept")]
    Cancelled,
    #[error("the staging database failed its checks: {0}")]
    StagingCheck(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl ImportError {
    /// The error for the log file, without paths or anything read from the backup. There is no
    /// catch-all, so a new variant has to decide.
    pub fn for_log(&self) -> String {
        match self {
            ImportError::Snapshot(e) => e.for_log(),
            ImportError::StagingExists(_) => "a staging database already exists".into(),
            ImportError::StagingCheck(_) => "the staging database failed its checks".into(),
            ImportError::Storage(e) => e.for_log(),
            ImportError::Sqlite(e) => crate::schema::sqlite_for_log(e),
            ImportError::Io(e) => format!("input/output error: {}", e.kind()),
            ImportError::SourceChanged
            | ImportError::Mismatch { .. }
            | ImportError::DiskFull
            | ImportError::Cancelled => self.to_string(),
        }
    }
}

/// Controls for a long import. The defaults import with no progress reports and no cancellation.
#[derive(Default)]
pub struct ImportOptions<'a> {
    /// Looked at throughout; once set, the import stops with `ImportError::Cancelled`.
    pub cancel: Cancel,
    /// Called after each table is copied with (tables done, tables in total).
    pub progress: Option<&'a dyn Fn(usize, usize)>,
    /// Test hook: SQLite's `max_page_count` for the staging file, to make a full disk happen on demand.
    pub page_limit: Option<u32>,
}

/// Imports a backup into `workspace/staging.sqlite`, leaving the backup untouched.
///
/// 1. Inspect the backup (refusals happen here, before anything is created).
/// 2. Copy it into the workspace and check the copy's checksum against the inspection.
/// 3. Build a new Rust database at `staging.sqlite.partial` and copy every table in one transaction,
///    letting Flutter's own FTS triggers index the live rows (FTS5 `rebuild` would also index
///    soft-deleted rows, which Flutter never does).
/// 4. Compare every value and its storage class in both directions, then run SQLite's integrity,
///    FTS5 and foreign-key checks.
/// 5. Rename the partial file to `staging.sqlite`, so an interrupted import never looks complete,
///    and remove the copy of the backup.
///
/// Nothing is written to `sync_log` and no network work starts: pending sync state comes across as is.
pub fn import_snapshot(source: &Path, workspace: &Path) -> Result<ImportReport, ImportError> {
    import_snapshot_with(source, workspace, &ImportOptions::default())
}

/// `import_snapshot` with progress reports, cancellation and (for tests) a page limit.
/// Any failure after the staging file is created removes it, so nothing half-built is left.
pub fn import_snapshot_with(
    source: &Path,
    workspace: &Path,
    options: &ImportOptions,
) -> Result<ImportReport, ImportError> {
    let imported = import_unless_stopped(source, workspace, options);
    options.cancel.or_stopped(imported, ImportError::Cancelled)
}

fn import_unless_stopped(
    source: &Path,
    workspace: &Path,
    options: &ImportOptions,
) -> Result<ImportReport, ImportError> {
    let cancel = &options.cancel;
    let snapshot = inspect_snapshot_with(source, cancel)?;
    let staging = workspace.join(STAGING);
    if staging.exists() {
        return Err(ImportError::StagingExists(staging));
    }
    std::fs::create_dir_all(workspace)?;
    let copy = workspace.join(SOURCE_COPY);
    let partial = workspace.join(format!("{STAGING}.partial"));
    let journal = PathBuf::from(format!("{}-journal", partial.display()));
    let attempt = || -> Result<ImportReport, ImportError> {
        let mut to = std::fs::File::create(&copy)?;
        read_file(source, cancel, |part| to.write_all(part))?;
        drop(to);
        if hash_file(&copy, cancel)?.sha256 != snapshot.sha256 {
            return Err(ImportError::SourceChanged);
        }
        for stale in [&partial, &journal] {
            if stale.exists() {
                std::fs::remove_file(stale)?;
            }
        }
        let (copied, relationship_warnings) = build_staging(&partial, &copy, options)?;
        // The checksum and the report come before the rename, so a failure in either leaves nothing staged.
        if hash_file(&copy, cancel)?.sha256 != snapshot.sha256 {
            return Err(ImportError::SourceChanged);
        }
        let report = ImportReport {
            snapshot: snapshot.clone(),
            staging: staging.clone(),
            tables: copied,
            relationship_warnings,
        };
        write_report(&workspace.join(REPORT), &report)?;
        std::fs::rename(&partial, &staging)?;
        // As large as the backup, which you still have, and the report has its checksum.
        let _ = std::fs::remove_file(&copy);
        Ok(report)
    };
    attempt().map_err(|e| {
        // Nothing half-built stays behind, and the copy goes too: on a full disk it is the largest file.
        for leftover in [&partial, &journal, &copy] {
            let _ = std::fs::remove_file(leftover);
        }
        if is_disk_full(&e) {
            ImportError::DiskFull
        } else {
            e
        }
    })
}

/// SQLite's SQLITE_FULL or the operating system's "no space left on device".
fn is_disk_full(e: &ImportError) -> bool {
    let sqlite_full =
        |s: &rusqlite::Error| s.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull);
    match e {
        ImportError::Sqlite(s) => sqlite_full(s),
        ImportError::Io(io) => io.kind() == std::io::ErrorKind::StorageFull,
        ImportError::Storage(s) => s.is_disk_full(),
        _ => false,
    }
}

/// Builds the staging database at `partial` from the workspace copy: copy, compare, check.
fn build_staging(
    partial: &Path,
    copy: &Path,
    options: &ImportOptions,
) -> Result<(Vec<CopiedTable>, Vec<String>), ImportError> {
    let mut conn = crate::open(partial)?;
    options.cancel.watch(&mut conn)?;
    if let Some(pages) = options.page_limit {
        let _: i64 = conn.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |r| {
            r.get(0)
        })?;
    }
    conn.execute("ATTACH DATABASE ?1 AS src", [immutable_uri(copy)])?;

    let expected = Connection::open_in_memory()?;
    expected.execute_batch(crate::schema::FLUTTER_27_SQL)?;
    let tables: Vec<(String, Vec<String>)> = tables(&expected)?
        .into_iter()
        .filter(|(n, _)| n != FTS_TABLE)
        .collect();

    let tx = conn.transaction()?;
    for (done, (name, columns)) in tables.iter().enumerate() {
        // Identifiers come from our own schema, never from the backup.
        let list = columns
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ");
        tx.execute(&format!("INSERT INTO main.\"{name}\" ({list}) SELECT {list} FROM src.\"{name}\" ORDER BY rowid"), [])?;
        if let Some(report) = options.progress {
            report(done + 1, tables.len());
        }
        if options.cancel.is_set() {
            return Err(ImportError::Cancelled);
        }
    }
    tx.commit()?;

    let mut copied = Vec::new();
    for (name, columns) in &tables {
        let typed = columns
            .iter()
            .map(|c| format!("\"{c}\", typeof(\"{c}\")"))
            .collect::<Vec<_>>()
            .join(", ");
        let diff = |from: &str, minus: &str| -> rusqlite::Result<u64> {
            conn.query_row(&format!("SELECT count(*) FROM (SELECT {typed} FROM {from}.\"{name}\" EXCEPT SELECT {typed} FROM {minus}.\"{name}\")"), [], |r| r.get::<_, i64>(0)).map(|n| n as u64)
        };
        let (missing, extra) = (diff("src", "main")?, diff("main", "src")?);
        let count = |db: &str| {
            conn.query_row(&format!("SELECT count(*) FROM {db}.\"{name}\""), [], |r| {
                r.get::<_, i64>(0)
            })
        };
        let rows = count("main")?;
        if missing + extra > 0 || rows != count("src")? {
            return Err(ImportError::Mismatch {
                table: name.clone(),
                missing,
                extra,
            });
        }
        copied.push(CopiedTable {
            name: name.clone(),
            rows: rows as u64,
        });
    }
    conn.execute("DETACH DATABASE src", [])?;

    let integrity: String = conn.query_row("PRAGMA main.integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(ImportError::StagingCheck(integrity));
    }
    conn.execute(
        &format!("INSERT INTO {FTS_TABLE} ({FTS_TABLE}) VALUES ('integrity-check')"),
        [],
    )
    .map_err(|e| ImportError::StagingCheck(format!("full-text index: {e}")))?;
    let relationship_warnings = conn
        .prepare("SELECT \"table\", rowid, parent FROM pragma_foreign_key_check")?
        .query_map([], |r| {
            Ok(format!(
                "{} row {} refers to a missing {} row",
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((copied, relationship_warnings))
}

/// The import report, kept beside the staging database for the preview and for later reference.
/// It holds counts, the checksum and warnings: no row data and no secrets.
fn write_report(path: &Path, report: &ImportReport) -> Result<(), ImportError> {
    let json = serde_json::json!({
        "flutter_schema": report.snapshot.flutter_schema,
        "sha256": report.snapshot.sha256,
        "size_bytes": report.snapshot.size_bytes,
        "tables": report.tables.iter().map(|t| (t.name.clone(), serde_json::Value::from(t.rows))).collect::<serde_json::Map<_, _>>(),
        "deleted": report.snapshot.tables.iter().filter_map(|t| t.deleted.map(|d| (t.name.clone(), serde_json::Value::from(d)))).collect::<serde_json::Map<_, _>>(),
        "warnings": report.snapshot.warnings,
        "relationship_warnings": report.relationship_warnings,
    });
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json).unwrap_or_default(),
    )?;
    Ok(())
}
