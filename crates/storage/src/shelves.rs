//! Shelves: which an item is on, putting it on one and taking it off. See record 0007.
//!
//! Nothing is ever removed from the tables: an item that was taken off stays as a marked row, as in
//! MyMediaScanner. An imported shelf may have gaps in its positions, and several items at one.

use rusqlite::{Connection, Transaction, params};

use crate::sync_log::{Entity, Operation, change_in, logged_change};

#[derive(Debug, Clone, PartialEq)]
pub struct Shelf {
    pub id: String,
    /// Two shelves may have the same name.
    pub name: String,
    /// Whether the item that was asked about is on it.
    pub has_item: bool,
    /// How many items it has, without those in the trash.
    pub items: usize,
}

/// Every shelf, in the detail panel's order, and whether `item` is on it.
pub fn list(conn: &Connection, item: &str) -> rusqlite::Result<Vec<Shelf>> {
    conn.prepare(
        "SELECT s.id, s.name, count(m.id), coalesce(max(m.id = ?1), 0)
         FROM shelves s
         LEFT JOIN shelf_items i ON i.shelf_id = s.id AND i.deleted = 0
         LEFT JOIN media_items m ON m.id = i.media_item_id AND m.deleted = 0
         WHERE s.deleted = 0 GROUP BY s.id ORDER BY s.sort_order, s.name COLLATE NOCASE, s.id",
    )?
    .query_map([item], |r| {
        Ok(Shelf {
            id: r.get(0)?,
            name: r.get(1)?,
            items: r.get::<_, u32>(2)? as usize,
            has_item: r.get(3)?,
        })
    })?
    .collect()
}

/// Makes a shelf and puts the item on it. Returns its ID, or `None` (and makes nothing) if the item
/// is gone. The caller refuses an empty name.
pub fn create(
    conn: &mut Connection,
    name: &str,
    item: &str,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let id = uuid::Uuid::now_v7().to_string();
    let tx = conn.transaction()?;
    change_in(
        &tx,
        "INSERT INTO shelves (id, name, updated_at) VALUES (?1, ?2, ?3)",
        params![id, name.trim(), now_ms],
        Entity::Shelf,
        &id,
        Operation::Insert,
        now_ms,
    )?;
    if !put_in(&tx, &id, item, now_ms)? {
        return Ok(None);
    }
    tx.commit()?;
    Ok(Some(id))
}

/// Puts an item at the end of a shelf. Returns false (and logs nothing) if it is there already, or if
/// either is gone.
pub fn put(conn: &mut Connection, shelf: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let changed = put_in(&tx, shelf, item, now_ms)?;
    tx.commit()?;
    Ok(changed)
}

/// Takes an item off a shelf. Returns false (and logs nothing) if it isn't there.
pub fn take_off(
    conn: &mut Connection,
    shelf: &str,
    item: &str,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE shelf_items SET deleted = 1, updated_at = ?3
         WHERE shelf_id = ?1 AND media_item_id = ?2 AND deleted = 0",
        params![shelf, item, now_ms],
        Entity::ShelfItem,
        &format!("{shelf}|{item}"),
        Operation::Delete,
        now_ms,
    )
}

/// After the last one, which may be in the trash: it keeps its place there.
fn put_in(tx: &Transaction, shelf: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    change_in(
        tx,
        "INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at, deleted)
         SELECT s.id, m.id,
                (SELECT coalesce(max(position) + 1, 0) FROM shelf_items
                 WHERE shelf_id = s.id AND deleted = 0), ?3, 0
         FROM shelves s, media_items m
         WHERE s.id = ?1 AND s.deleted = 0 AND m.id = ?2 AND m.deleted = 0
         ON CONFLICT (shelf_id, media_item_id)
         DO UPDATE SET deleted = 0, position = excluded.position, updated_at = excluded.updated_at
         WHERE deleted <> 0",
        params![shelf, item, now_ms],
        Entity::ShelfItem,
        &format!("{shelf}|{item}"),
        Operation::Insert,
        now_ms,
    )
}
