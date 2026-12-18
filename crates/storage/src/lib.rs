//! SQLite storage for Rusty Media Scanner: schema, migrations and (later) the database worker,
//! repositories, import and backup. Only this crate depends on `rusqlite`.

pub mod schema;

pub use schema::{APPLICATION_ID, SCHEMA_VERSION, StorageError, open};
