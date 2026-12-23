//! Saving a backup of the library from the window: its steps, the name it suggests and why one couldn't
//! be saved. The dialog is in `app`; restoring one is in `import`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use jiff::tz::TimeZone;
use scanner_storage::StorageError;

use crate::collection_table::{Failure, local_time};

/// A backup, once asked for in the Backup & restore dialog.
pub enum Backup {
    /// The save panel is open.
    Choosing,
    /// Until it is saved, or has stopped after its flag was set.
    Saving(Arc<AtomicBool>),
    Cancelled,
    /// Where it was saved, with the home folder as `~`.
    Saved(String),
    Failed(Failure),
}

impl Backup {
    /// Until it is done the dialog stays, and nothing else can start.
    pub fn busy(&self) -> bool {
        matches!(self, Backup::Choosing | Backup::Saving(_))
    }
}

/// A new name each time, so that the panel doesn't offer to replace the last one. One dot only: with
/// two, GPUI's way round a macOS fault can take the ending off.
pub fn suggested_name(now: i64, zone: &TimeZone) -> String {
    let time = local_time(now, zone, "%Y-%m-%d-%H%M%S");
    format!("rusty-media-scanner-backup-{time}.sqlite")
}

/// Why a backup couldn't be saved, and what to do. Nothing half-written is left.
pub fn failure(e: &StorageError) -> Failure {
    let (title, message) = match e {
        StorageError::Exists(_) => (
            "There is already a file with that name",
            "A backup never replaces a file. Choose another name.".into(),
        ),
        e if e.is_disk_full() => (
            "There isn't enough disk space",
            "Free some space, or choose another disk, and try again.".into(),
        ),
        e => ("The backup couldn't be saved", format!("{e}.")),
    };
    Failure {
        title,
        message,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suggested_name_has_the_local_time_and_one_dot() {
        let zone = TimeZone::fixed(jiff::tz::offset(10));
        // 2026-12-22 23:05:07 UTC.
        assert_eq!(
            suggested_name(1_797_980_707_000, &zone),
            "rusty-media-scanner-backup-2026-12-23-090507.sqlite"
        );
    }

    #[test]
    fn a_full_disk_is_said_plainly() {
        assert_eq!(
            failure(&StorageError::DiskFull).title,
            "There isn't enough disk space"
        );
    }
}
