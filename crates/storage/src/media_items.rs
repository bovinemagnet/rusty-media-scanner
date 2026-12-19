//! Media item repository: each mutation and its `sync_log` entry commit together.

use rusqlite::{Connection, OptionalExtension, ToSql, params};
use scanner_domain::catalogue::{MediaSummary, MediaType};

use crate::sync_log::{Entity, Operation, logged_change};

/// The fields a new item starts with; everything else takes the schema's defaults.
#[derive(Debug, Clone, Default)]
pub struct NewMediaItem {
    pub barcode: String,
    pub barcode_type: String,
    pub media_type: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub year: Option<i64>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub format: Option<String>,
    /// Kept in `extra_metadata`.
    pub resolution: Option<String>,
}

/// What the add and edit form holds: the columns MyMediaScanner's `EditableMetadataForm` lets the
/// user change, as stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemMetadata {
    pub media_type: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub year: Option<i64>,
    pub publisher: Option<String>,
    pub format: Option<String>,
    /// `extra_metadata.resolution`, if it is text.
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaItemRow {
    pub id: String,
    pub title: String,
    pub media_type: String,
    pub year: Option<i64>,
    pub updated_at: i64,
}

/// Adds an owned item with a new UUID v7 and logs the insert, in one transaction. It is acquired now,
/// as in MyMediaScanner's `SaveMediaItemUseCase`.
pub fn add(conn: &mut Connection, item: &NewMediaItem, now_ms: i64) -> rusqlite::Result<String> {
    let id = uuid::Uuid::now_v7().to_string();
    logged_change(conn,
        "INSERT INTO media_items (id, barcode, barcode_type, media_type, title, subtitle, year, publisher, format, description, extra_metadata, date_added, date_scanned, updated_at, acquired_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, iif(?11 IS NULL, '{}', json_object('resolution', ?11)), ?12, ?12, ?12, ?12)",
        params![id, item.barcode, item.barcode_type, item.media_type, item.title, item.subtitle, item.year, item.publisher, item.format, item.description, item.resolution, now_ms],
        Entity::MediaItem, &id, Operation::Insert, now_ms)?;
    Ok(id)
}

/// Adds an item the user typed in, with the barcode MyMediaScanner makes up for one
/// (`ManualAddScreen`): unique, and recognisable as made up.
pub fn add_by_hand(
    conn: &mut Connection,
    item: &ItemMetadata,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let item = item.clone();
    let item = NewMediaItem {
        barcode: format!("MANUAL-{}", uuid::Uuid::now_v7()),
        barcode_type: "MANUAL".into(),
        media_type: item.media_type,
        title: item.title,
        subtitle: item.subtitle,
        year: item.year,
        description: item.description,
        publisher: item.publisher,
        format: item.format,
        resolution: item.resolution,
    };
    add(conn, &item, now_ms)
}

/// A live item's form fields, or `None` if there is no such item.
pub fn metadata(conn: &Connection, id: &str) -> rusqlite::Result<Option<ItemMetadata>> {
    conn.query_row(
        "SELECT media_type, title, subtitle, description, year, publisher, format,
                CASE WHEN json_valid(extra_metadata)
                     THEN iif(json_type(extra_metadata, '$.resolution') = 'text',
                              json_extract(extra_metadata, '$.resolution'), NULL) END
         FROM media_items WHERE id = ?1 AND deleted = 0",
        [id],
        |r| {
            Ok(ItemMetadata {
                media_type: r.get(0)?,
                title: r.get(1)?,
                subtitle: r.get(2)?,
                description: r.get(3)?,
                year: r.get(4)?,
                publisher: r.get(5)?,
                format: r.get(6)?,
                resolution: r.get(7)?,
            })
        },
    )
    .optional()
}

/// Saves the fields that differ between `before` and `after`, and logs the update with the full row.
/// MyMediaScanner writes the whole row back; writing only what the user changed keeps whatever else
/// the row holds, including a value this app can't read or a change made since the form opened.
/// Returns false (and logs nothing) if the item is gone, and true without writing if nothing differs.
pub fn edit(
    conn: &mut Connection,
    id: &str,
    before: &ItemMetadata,
    after: &ItemMetadata,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let fields: [(&str, &dyn ToSql, bool); 8] = [
        (
            "media_type = ?",
            &after.media_type,
            after.media_type != before.media_type,
        ),
        ("title = ?", &after.title, after.title != before.title),
        (
            "subtitle = ?",
            &after.subtitle,
            after.subtitle != before.subtitle,
        ),
        (
            "description = ?",
            &after.description,
            after.description != before.description,
        ),
        ("year = ?", &after.year, after.year != before.year),
        (
            "publisher = ?",
            &after.publisher,
            after.publisher != before.publisher,
        ),
        ("format = ?", &after.format, after.format != before.format),
        // SQLite edits the JSON text in place, so every other key keeps its order and its value.
        (
            match after.resolution {
                Some(_) => "extra_metadata = json_set(extra_metadata, '$.resolution', ?)",
                None => "extra_metadata = json_remove(extra_metadata, coalesce(?, '$.resolution'))",
            },
            &after.resolution,
            after.resolution != before.resolution,
        ),
    ];
    let (mut set, mut values): (Vec<&str>, Vec<&dyn ToSql>) = fields
        .into_iter()
        .filter(|(_, _, changed)| *changed)
        .map(|(sql, value, _)| (sql, value))
        .unzip();
    if set.is_empty() {
        return Ok(true);
    }
    set.push("updated_at = ?");
    values.extend([&now_ms as &dyn ToSql, &id]);
    logged_change(
        conn,
        &format!(
            "UPDATE media_items SET {} WHERE id = ? AND deleted = 0",
            set.join(", ")
        ),
        &values[..],
        Entity::MediaItem,
        id,
        Operation::Update,
        now_ms,
    )
}

/// Changes a live item's title and logs the update. Returns false (and logs nothing) if there is no such item.
pub fn rename(conn: &mut Connection, id: &str, title: &str, now_ms: i64) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE media_items SET title = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = 0",
        params![id, title, now_ms],
        Entity::MediaItem,
        id,
        Operation::Update,
        now_ms,
    )
}

/// Soft-deletes a live item (`deleted = 1`, which also removes it from search) and logs the delete with the full row.
pub fn soft_delete(conn: &mut Connection, id: &str, now_ms: i64) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE media_items SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
        params![id, now_ms],
        Entity::MediaItem,
        id,
        Operation::Delete,
        now_ms,
    )
}

/// Brings a soft-deleted item back, and logs an update with the full row, as MyMediaScanner does, so
/// that other devices bring it back too. Returns false (and logs nothing) if it isn't in the trash.
pub fn restore(conn: &mut Connection, id: &str, now_ms: i64) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE media_items SET deleted = 0, updated_at = ?2 WHERE id = ?1 AND deleted = 1",
        params![id, now_ms],
        Entity::MediaItem,
        id,
        Operation::Update,
        now_ms,
    )
}

const ROW: &str = "m.id, m.title, m.media_type, m.year, m.updated_at";

fn row(r: &rusqlite::Row) -> rusqlite::Result<MediaItemRow> {
    Ok(MediaItemRow {
        id: r.get(0)?,
        title: r.get(1)?,
        media_type: r.get(2)?,
        year: r.get(3)?,
        updated_at: r.get(4)?,
    })
}

/// Live items, by title.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<MediaItemRow>> {
    conn.prepare(&format!(
        "SELECT {ROW} FROM media_items m WHERE m.deleted = 0 ORDER BY m.title, m.id"
    ))?
    .query_map([], row)?
    .collect()
}

/// Soft-deleted items, wishlist included, the most recently deleted first; `updated_at` is when each
/// was deleted.
pub fn trash(conn: &Connection) -> rusqlite::Result<Vec<MediaItemRow>> {
    conn.prepare(&format!(
        "SELECT {ROW} FROM media_items m WHERE m.deleted = 1 ORDER BY m.updated_at DESC, m.id"
    ))?
    .query_map([], row)?
    .collect()
}

/// MyMediaScanner's FTS5 query (`_buildFtsQuery`): every word quoted, so punctuation in user input
/// can't form query syntax, and the last word matched as a prefix. Empty for blank input.
fn fts_query(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words
        .iter()
        .enumerate()
        .map(|(ix, word)| {
            let word = word.replace('"', "\"\"");
            if ix + 1 == words.len() {
                format!("\"{word}\"*")
            } else {
                format!("\"{word}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const MATCHING: &str = "FROM media_items_fts f JOIN media_items m ON m.rowid = f.rowid
     WHERE media_items_fts MATCH ?1 AND m.deleted = 0 ORDER BY f.rank, m.rowid";

/// Live items whose indexed text (title, subtitle, description, publisher and genres; not the
/// barcode) matches every word of `text`, best match first, as MyMediaScanner searches. The
/// wishlist is included; the collection view leaves it out.
pub fn search(conn: &Connection, text: &str) -> rusqlite::Result<Vec<MediaItemRow>> {
    let query = fts_query(text);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    conn.prepare(&format!("SELECT {ROW} {MATCHING}"))?
        .query_map([query], row)?
        .collect()
}

/// The IDs `search` would return, in the same order.
pub fn search_ids(conn: &Connection, text: &str) -> rusqlite::Result<Vec<String>> {
    let query = fts_query(text);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    conn.prepare(&format!("SELECT m.id {MATCHING}"))?
        .query_map([query], |r| r.get(0))?
        .collect()
}

/// A JSON list column as MyMediaScanner's `_parseStringList` reads it: the strings of an array,
/// in order, and nothing for any other value. Invalid JSON also reads as nothing; MyMediaScanner's
/// `jsonDecode` would throw instead.
fn string_list(json: &str) -> Vec<String> {
    match serde_json::from_str(json) {
        Ok(serde_json::Value::Array(values)) => values
            .into_iter()
            .filter_map(|value| match value {
                serde_json::Value::String(text) => Some(text),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Owned live items as collection rows: MyMediaScanner's collection leaves out the wishlist, and
/// reads an unknown ownership status as owned. "Creator" is `subtitle`, which MyMediaScanner's
/// table shows as "Artist / Director"; nulls read as empty, and a year that doesn't fit a `u16` is
/// not shown.
pub fn summaries(conn: &Connection) -> rusqlite::Result<Vec<MediaSummary>> {
    conn.prepare(
        "SELECT id, title, subtitle, media_type, year, barcode, format, description, date_added,
                user_rating, genres FROM media_items
         WHERE deleted = 0 AND ownership_status IS NOT 'wishlist' ORDER BY title, id",
    )?
    .query_map([], |r| {
        let mut item = MediaSummary::new(
            r.get(0)?,
            r.get(1)?,
            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            MediaType::from_stored(&r.get::<_, String>(3)?),
        );
        item.year = r
            .get::<_, Option<i64>>(4)?
            .and_then(|y| u16::try_from(y).ok());
        item.barcode = r.get(5)?;
        item.format = r.get::<_, Option<String>>(6)?.unwrap_or_default();
        item.description = r.get::<_, Option<String>>(7)?.unwrap_or_default();
        item.date_added = r.get(8)?;
        item.user_rating = r.get(9)?;
        item.genres = string_list(&r.get::<_, String>(10)?);
        item.reindex();
        Ok(item)
    })?
    .collect()
}
