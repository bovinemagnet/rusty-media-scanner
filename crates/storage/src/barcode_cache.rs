//! Answers of the metadata services, kept for a while so that nobody is asked twice (`barcode_cache`).
//! The rows are MyMediaScanner's, and are never synced.

use rusqlite::{Connection, OptionalExtension, params};
use scanner_domain::barcode::cache_key;
use scanner_domain::lookup::Source;

/// Seven days, as in MyMediaScanner.
const KEPT_FOR_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// An answer as its service gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    /// The service, as MyMediaScanner names it.
    pub source: String,
    pub json: String,
}

/// The answer kept for a barcode, unless it is too old.
pub fn kept(conn: &Connection, barcode: &str, now_ms: i64) -> rusqlite::Result<Option<Kept>> {
    conn.query_row(
        "SELECT source_api, response_json FROM barcode_cache
         WHERE barcode = ?1 AND cached_at BETWEEN ?2 AND ?3",
        params![cache_key(barcode), now_ms - KEPT_FOR_MS, now_ms],
        |r| {
            Ok(Kept {
                source: r.get(0)?,
                json: r.get(1)?,
            })
        },
    )
    .optional()
}

/// Keeps an answer, in place of an older one for the same barcode.
pub fn keep(
    conn: &Connection,
    barcode: &str,
    source: Source,
    json: &str,
    now_ms: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO barcode_cache (barcode, media_type_hint, response_json, source_api, cached_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            cache_key(barcode),
            source.media_type().map(|media_type| media_type.name()),
            json,
            source.name(),
            now_ms
        ],
    )?;
    Ok(())
}

/// Lets go of an answer that can't be read.
pub fn forget(conn: &Connection, barcode: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM barcode_cache WHERE barcode = ?1",
        [cache_key(barcode)],
    )?;
    Ok(())
}
