//! SQLite storage for Rusty Media Scanner: schema, migrations and (later) the database worker,
//! repositories, import and backup. Only this crate depends on `rusqlite`.

pub mod barcode_cache;
pub mod batches;
pub mod cancel;
pub mod data_dir;
pub mod import;
pub mod locations;
pub mod media_items;
pub mod organised;
pub mod paths;
pub mod preview;
pub mod schema;
pub mod settings;
pub mod shelves;
pub mod snapshot;
pub mod sync_log;
pub mod tags;
pub mod worker;

pub use cancel::Cancel;
pub use data_dir::{
    BackupInfo, BackupOptions, DataDir, Failpoint, Recovery, backup_to, backup_to_with,
    validate_backup,
};
pub use import::{
    CopiedTable, ImportError, ImportOptions, ImportReport, import_snapshot, import_snapshot_with,
};
pub use media_items::{BarcodeMatch, ItemDetails, ItemMetadata, MediaItemRow, NewMediaItem};
pub use organised::{InSeries, Loan, Organised};
pub use paths::{BUNDLE_ID, default_data_dir};
pub use preview::{
    Attention, ImportPreview, ItemCounts, MediaCheck, preview_import, preview_import_with,
    preview_restore, preview_restore_with,
};
pub use schema::{APPLICATION_ID, SCHEMA_VERSION, StorageError, open};
pub use settings::{PostgresSettings, Settings, load_settings, save_settings};
pub use snapshot::{SnapshotError, SnapshotReport, TableSummary, inspect_snapshot};
pub use sync_log::{Entity, Operation};
pub use worker::{Database, SharedClose};
