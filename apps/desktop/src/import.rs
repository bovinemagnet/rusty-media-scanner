//! Bringing a library in from the window, by importing a MyMediaScanner backup or restoring one of
//! this app's own: reading it into a workspace while the library stays open, and the words for what
//! it holds or why it can't be used. The dialog is in `app`, and the same for both.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use scanner_storage::{
    Attention, Cancel, DataDir, ImportError, ImportOptions, ImportPreview, ImportReport,
    ItemCounts, SnapshotError, StorageError, preview_import_with, preview_restore_with,
};

use crate::collection_table::Failure;

/// Names of unknown tables and columns shown before "and N more".
const NAMED: usize = 5;

/// What kind of file the library comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A MyMediaScanner backup.
    Import,
    /// A Rusty Media Scanner backup.
    Restore,
}

impl Kind {
    /// The names of its workspaces start with this.
    fn workspace(self) -> &'static str {
        match self {
            Kind::Import => "import-",
            Kind::Restore => "restore-",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Import => "Import from MyMediaScanner",
            Kind::Restore => "Restore a backup",
        }
    }

    /// The button that confirms it on a first run.
    pub fn verb(self) -> &'static str {
        match self {
            Kind::Import => "Import",
            Kind::Restore => "Restore",
        }
    }

    pub fn swapping(self) -> &'static str {
        match self {
            Kind::Import => "Opening the imported library…",
            Kind::Restore => "Opening the restored library…",
        }
    }

    pub fn unfinished(self) -> &'static str {
        match self {
            Kind::Import => "The import couldn't be finished",
            Kind::Restore => "The restore couldn't be finished",
        }
    }

    pub fn done(self, items: u64) -> String {
        let items = count(items, "item", "items");
        match self {
            Kind::Import => format!("Imported {items} from MyMediaScanner."),
            Kind::Restore => format!("Restored {items} from a backup."),
        }
    }
}

/// An import or a restore, from the file panel to the swap. Its `cancel` also tells it from an
/// earlier one.
pub struct Import {
    pub kind: Kind,
    pub step: Step,
    pub cancel: Arc<AtomicBool>,
}

pub enum Step {
    /// The file panel is open.
    Choosing,
    Reading,
    Ready(Arc<Staged>),
    /// The libraries are being swapped, which can't be cancelled.
    Swapping,
    Refused(Failure),
}

/// A backup read into a workspace, ready to be swapped in or discarded.
pub struct Staged {
    /// The database to swap in.
    pub file: PathBuf,
    pub items: ItemCounts,
    /// What else it brings, and what to know first: one line each.
    pub notes: Vec<String>,
    /// MyMediaScanner's schema and the changes it hadn't synced, for the log.
    pub flutter: Option<(u32, u64)>,
    workspace: Workspace,
}

#[derive(Clone)]
struct Workspace {
    folder: PathBuf,
    name: String,
    /// The library's folder was made for this import.
    made: bool,
}

impl Workspace {
    fn discard(&self) {
        if let Err(e) = DataDir::new(&self.folder).discard(&self.name) {
            tracing::warn!(error = %e.for_log(), "an import's workspace couldn't be removed");
        }
        if self.made {
            // Only an empty folder can be removed this way.
            let _ = std::fs::remove_dir(&self.folder);
        }
    }
}

impl Staged {
    pub fn discard(&self) {
        self.workspace.discard();
    }
}

/// Reads a backup into a workspace beside the open library, which it doesn't touch. Blocks. Anything
/// but success leaves nothing behind.
pub fn read(
    kind: Kind,
    folder: &Path,
    backup: &Path,
    stamp: i64,
    cancel: &Cancel,
) -> Result<Staged, ImportError> {
    let dir = DataDir::new(folder);
    for kind in [Kind::Import, Kind::Restore] {
        if let Err(e) = dir.clear_abandoned(kind.workspace()) {
            tracing::warn!(error = %e.for_log(), "an earlier import's workspace couldn't be removed");
        }
    }
    let workspace = Workspace {
        folder: folder.into(),
        name: format!("{}{stamp}", kind.workspace()),
        made: !folder.exists(),
    };
    let staged = match kind {
        Kind::Import => read_import(&dir, backup, &workspace, cancel),
        Kind::Restore => {
            read_restore(&dir, backup, &workspace, cancel).map_err(ImportError::Storage)
        }
    };
    // Whether it stopped, failed or had just finished.
    let staged = match cancel.is_set() {
        true => Err(ImportError::Cancelled),
        false => staged,
    };
    if staged.is_err() {
        workspace.discard();
    }
    staged
}

fn read_import(
    dir: &DataDir,
    backup: &Path,
    workspace: &Workspace,
    cancel: &Cancel,
) -> Result<Staged, ImportError> {
    let options = ImportOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let report = dir.import_with(backup, &workspace.name, &options)?;
    let preview = preview_import_with(&report.staging, None, &options.cancel)?;
    Ok(Staged {
        items: preview.items,
        notes: notes(&report, &preview),
        flutter: Some((report.snapshot.flutter_schema, preview.pending_changes)),
        file: report.staging,
        workspace: workspace.clone(),
    })
}

fn read_restore(
    dir: &DataDir,
    backup: &Path,
    workspace: &Workspace,
    cancel: &Cancel,
) -> Result<Staged, StorageError> {
    let file = dir.stage_restore_with(backup, &workspace.name, cancel)?;
    let name = backup.file_name().unwrap_or_default().to_string_lossy();
    Ok(Staged {
        items: preview_restore_with(&file, cancel)?,
        notes: vec![format!("From {name}.")],
        flutter: None,
        file,
        workspace: workspace.clone(),
    })
}

const NO_SPACE: &str = "There isn't enough disk space";

fn read_only() -> (&'static str, String) {
    (
        "The library's folder can't be written",
        "Check the folder's permissions and try again.".into(),
    )
}

/// Why a backup can't be restored, and what to do. Reading one changes nothing.
fn restore_failure(e: &StorageError) -> (&'static str, String) {
    const OWN: &str = "Choose a file made with Create backup in Rusty Media Scanner.";
    match e {
        StorageError::NotRustDatabase => (
            "This isn't a Rusty Media Scanner backup",
            "If MyMediaScanner made it, choose Import from MyMediaScanner instead.".into(),
        ),
        StorageError::ForeignApplication(_) => {
            ("This isn't a Rusty Media Scanner backup", OWN.into())
        }
        StorageError::InvalidBackup(why) => (
            "This backup can't be used",
            // SQLite can list a hundred faults.
            format!(
                "It didn't pass its checks: {}. {OWN}",
                why.lines().next().unwrap_or_default()
            ),
        ),
        StorageError::NewerSchema { found, supported } => (
            "This backup is from a newer version",
            format!(
                "It uses schema {found}, and this version reads up to {supported}. Update Rusty Media Scanner to restore it."
            ),
        ),
        StorageError::ReadOnly(_) => read_only(),
        e if e.is_disk_full() => (
            NO_SPACE,
            "A restore needs room for another copy of the library. Free some space and try again."
                .into(),
        ),
        StorageError::Io(_) => ("The backup couldn't be read", format!("{e}.")),
        _ => ("The backup couldn't be restored", format!("{e}.")),
    }
}

/// Why a backup can't be used, and what to do. Reading one changes nothing.
pub fn failure(kind: Kind, e: &ImportError) -> Failure {
    let (title, message) = match (kind, e) {
        (Kind::Restore, ImportError::Storage(e)) => restore_failure(e),
        _ => import_failure(e),
    };
    Failure {
        title,
        message: format!("{message} Nothing was changed."),
        ..Default::default()
    }
}

fn import_failure(e: &ImportError) -> (&'static str, String) {
    const MAKE_ONE: &str =
        "In MyMediaScanner, open Backup & restore and choose Create backup, then import that file.";
    match e {
        ImportError::Snapshot(e) => match e {
            SnapshotError::NotSqlite
            | SnapshotError::NotFlutter(_)
            | SnapshotError::ForeignApplication(_) => {
                ("This isn't a MyMediaScanner backup", MAKE_ONE.to_string())
            }
            SnapshotError::RustDatabase => (
                "This is a Rusty Media Scanner library",
                "Only a backup made by MyMediaScanner can be imported here. To bring this one back, choose Restore instead.".into(),
            ),
            SnapshotError::Incomplete(_) => (
                "This backup is incomplete",
                format!("Some of its changes are in another file beside it, so it is probably a copy of a library in use. {MAKE_ONE}"),
            ),
            SnapshotError::Corrupt(_) => (
                "This backup is damaged",
                format!("It didn't pass its checks. {MAKE_ONE}"),
            ),
            SnapshotError::NewerSchema { found } => (
                "This backup is from a newer MyMediaScanner",
                format!("It uses schema {found}, and this version reads up to 27. Update Rusty Media Scanner to import it."),
            ),
            SnapshotError::OlderSchema { found } => (
                "This backup is from an older MyMediaScanner",
                format!("It uses schema {found}, and this version reads 26 and 27. Update MyMediaScanner, open it once, and make a new backup."),
            ),
            SnapshotError::Io(_) | SnapshotError::Sqlite(_) => {
                ("The backup couldn't be read", format!("{e}."))
            }
        },
        ImportError::DiskFull => (
            NO_SPACE,
            "An import needs room for two more copies of the backup. Free some space and try again.".into(),
        ),
        ImportError::SourceChanged => (
            "The backup changed while it was being read",
            "Wait until nothing is writing to it, and try again.".into(),
        ),
        ImportError::Storage(StorageError::ReadOnly(_)) => read_only(),
        ImportError::StagingExists(_)
        | ImportError::Mismatch { .. }
        | ImportError::Cancelled
        | ImportError::StagingCheck(_)
        | ImportError::Storage(_)
        | ImportError::Sqlite(_)
        | ImportError::Io(_) => ("The backup couldn't be imported", format!("{e}.")),
    }
}

/// "1 item", "2 items".
pub fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "a", "a and b", "a, b and c".
fn list(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The items, divided as the window shows them.
pub fn items(items: &ItemCounts) -> String {
    let mut parts = vec![format!(
        "{} in the collection",
        count(items.collection, "item", "items")
    )];
    if items.wishlist > 0 {
        parts.push(format!("{} on the wishlist", items.wishlist));
    }
    if items.trash > 0 {
        parts.push(format!("{} in Trash", items.trash));
    }
    format!("{}.", list(&parts))
}

/// What else the backup brings, and what to know before importing it: one line each.
fn notes(report: &ImportReport, preview: &ImportPreview) -> Vec<String> {
    let mut notes = Vec::new();
    let live = |table: &str| {
        report
            .snapshot
            .table(table)
            .map_or(0, |t| t.rows.saturating_sub(t.deleted.unwrap_or(0)))
    };
    let others: Vec<String> = [
        ("series", "series", "series"),
        ("tags", "tag", "tags"),
        ("locations", "location", "locations"),
        ("shelves", "shelf", "shelves"),
        ("borrowers", "borrower", "borrowers"),
        ("loans", "loan", "loans"),
        ("playlists", "playlist", "playlists"),
        ("rip_albums", "ripped album", "ripped albums"),
        ("batch_sessions", "batch session", "batch sessions"),
    ]
    .into_iter()
    .map(|(table, one, many)| (live(table), one, many))
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| count(n, one, many))
    .collect();
    if !others.is_empty() {
        notes.push(format!("It also brings {}.", list(&others)));
    }

    let mut again = Vec::new();
    for attention in &preview.attention {
        match attention {
            Attention::SyncStaysPaused {
                pending_changes,
                conflicts,
            } => {
                let mut kept = Vec::new();
                if *pending_changes > 0 {
                    kept.push(count(
                        *pending_changes,
                        "unsynced change",
                        "unsynced changes",
                    ));
                }
                if *conflicts > 0 {
                    kept.push(count(*conflicts, "sync conflict", "sync conflicts"));
                }
                notes.push(format!("Nothing is synced. {} will be kept.", list(&kept)));
            }
            Attention::SelectRipLibraryFolder { .. } => again.push("the rip library folder".into()),
            Attention::SignInToTmdb { .. } => again.push("the TMDB sign-in".into()),
            Attention::ReenterApiKeys => again.push("API keys".into()),
            Attention::PreferencesStartFromDefaults => again.push("preferences".into()),
        }
    }
    if !again.is_empty() {
        notes.push(format!(
            "Not in a backup, so not imported: {}.",
            list(&again)
        ));
    }

    let media = &preview.media;
    let missing = media.not_on_this_computer.len() as u64;
    if missing > 0 {
        notes.push(format!(
            "{} not on this computer.",
            count(
                missing,
                "ripped file or folder is",
                "ripped files or folders are"
            )
        ));
    }
    let unchecked = media.could_not_check.len() as u64 + media.needs_folder;
    if unchecked > 0 {
        notes.push(format!(
            "{} be checked.",
            count(
                unchecked,
                "ripped file or folder couldn't",
                "ripped files or folders couldn't"
            )
        ));
    }
    let broken = report.relationship_warnings.len() as u64;
    if broken > 0 {
        notes.push(format!(
            "Kept as found: {} to something missing from the backup.",
            count(broken, "record that refers", "records that refer")
        ));
    }
    let unknown = &report.snapshot.warnings;
    if !unknown.is_empty() {
        let more = unknown.len().saturating_sub(NAMED);
        let mut named: Vec<String> = unknown.iter().take(NAMED).cloned().collect();
        if more > 0 {
            named.push(format!("{more} more"));
        }
        notes.push(format!("Unknown to this version: {}.", list(&named)));
    }
    notes
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn backup(tmp: &Path) -> PathBuf {
        let backup = tmp.join("backup.sqlite");
        std::fs::copy(
            "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite",
            &backup,
        )
        .unwrap();
        backup
    }

    #[test]
    fn the_preview_says_what_a_backup_brings_in_plain_words() {
        let tmp = tempfile::tempdir().unwrap();
        let mut report = DataDir::new(tmp.path().join("data"))
            .import(&backup(tmp.path()), "import-1")
            .unwrap();
        let mut preview = scanner_storage::preview_import(&report.staging, None).unwrap();
        assert_eq!(
            items(&preview.items),
            "6 items in the collection, 1 on the wishlist and 1 in Trash."
        );
        assert_eq!(
            notes(&report, &preview),
            [
                "It also brings 2 series, 2 tags, 2 locations, 1 shelf, 2 borrowers, 2 loans, 1 playlist, 2 ripped albums and 2 batch sessions.",
                "Nothing is synced. 35 unsynced changes and 2 sync conflicts will be kept.",
                "Not in a backup, so not imported: the rip library folder, the TMDB sign-in, preferences and API keys.",
                "6 ripped files or folders are not on this computer.",
            ]
        );
        // What a damaged or unusual backup adds.
        report.relationship_warnings = vec!["loans row 1 refers to a missing row".into()];
        report.snapshot.warnings = (0..7).map(|n| format!("unknown table t{n}")).collect();
        preview.media.needs_folder = 1;
        let notes = notes(&report, &preview);
        assert!(notes.contains(&"1 ripped file or folder couldn't be checked.".into()));
        assert!(
            notes
                .last()
                .unwrap()
                .ends_with("unknown table t4 and 2 more.")
        );
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with("Kept as found: 1 record that"))
        );
    }

    fn flag(set: bool) -> Cancel {
        Cancel::when(move || set)
    }

    #[test]
    fn a_cancelled_or_refused_read_leaves_nothing_even_where_there_was_no_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let backup = backup(tmp.path());
        let read = |backup: &Path, stamp, cancel: bool| {
            read(Kind::Import, &data, backup, stamp, &flag(cancel))
        };
        read(&backup, 1, false).unwrap().discard();
        assert!(!data.exists());
        assert!(matches!(
            read(&backup, 2, true),
            Err(ImportError::Cancelled)
        ));
        assert!(!data.exists());
        std::fs::write(&backup, "not a database").unwrap();
        assert!(read(&backup, 3, false).is_err());
        assert!(!data.exists());
        // What quitting at an earlier preview left goes with the next import, even a refused one.
        let abandoned = data.join("work/import-0");
        std::fs::create_dir_all(&abandoned).unwrap();
        std::fs::write(abandoned.join("staging.sqlite"), "a whole library").unwrap();
        assert!(read(&backup, 5, false).is_err());
        assert!(!data.join("work").exists());
        std::fs::remove_dir(&data).unwrap();
        // A folder that was already there stays.
        std::fs::create_dir(&data).unwrap();
        assert!(read(&backup, 4, false).is_err());
        assert!(data.exists());
    }
    #[test]
    fn a_restore_cancelled_while_it_was_read_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (own, backup) = (tmp.path().join("own"), tmp.path().join("mine.sqlite"));
        let database = DataDir::new(&own).open().unwrap();
        let to = backup.clone();
        database
            .call(move |conn| scanner_storage::backup_to(conn, &to))
            .unwrap();
        database.close().unwrap();
        let data = tmp.path().join("data");
        assert!(matches!(
            read(Kind::Restore, &data, &backup, 1, &flag(true)),
            Err(ImportError::Cancelled)
        ));
        assert!(!data.exists());
        assert!(read(Kind::Restore, &data, &backup, 2, &flag(false)).is_ok());
    }

    #[test]
    fn a_large_file_is_let_go_of_while_it_is_read_not_after() {
        let tmp = tempfile::tempdir().unwrap();
        let (data, large) = (tmp.path().join("data"), tmp.path().join("large"));
        std::fs::write(&large, vec![0; 4 << 20]).unwrap();
        for kind in [Kind::Import, Kind::Restore] {
            let looks = Arc::new(AtomicUsize::new(0));
            let seen = looks.clone();
            let count = Cancel::when(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                false
            });
            assert!(read(kind, &data, &large, 1, &count).is_err());
            let looks = looks.load(Ordering::SeqCst);
            assert!(looks > 4, "{kind:?}: {looks} looks at the flag");
        }
    }

    #[test]
    fn a_full_disk_or_a_protected_folder_is_said_plainly_for_a_restore_too() {
        let failure = |e| failure(Kind::Restore, &ImportError::Storage(e));
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        for e in [StorageError::DiskFull, StorageError::Io(full)] {
            assert_eq!(failure(e).title, "There isn't enough disk space");
        }
        let protected = failure(StorageError::ReadOnly("/private".into()));
        assert_eq!(protected.title, "The library's folder can't be written");
        assert!(!protected.message.contains("/private"));
        let damaged = failure(StorageError::InvalidBackup("page 3\npage 4".into()));
        assert!(damaged.message.contains("page 3. "));
        assert!(!damaged.message.contains("page 4"));
    }
}
