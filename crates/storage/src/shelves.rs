//! Shelves: which an item is on, putting it on one and taking it off, and each shelf with its items in
//! order. See record 0007.
//!
//! Nothing is ever removed from the tables: an item that was taken off stays as a marked row, as in
//! MyMediaScanner. An imported shelf may have gaps in its positions, and several items at one.

use rusqlite::{Connection, Transaction, params};

use crate::media_items::BarcodeMatch;
use crate::sync_log::{Entity, Operation, change_in, logged_change};

#[derive(Debug, Clone, PartialEq)]
pub struct Shelf {
    pub id: String,
    /// Two shelves may have the same name.
    pub name: String,
    pub description: Option<String>,
    /// Whether the item that was asked about is on it.
    pub has_item: bool,
    /// How many items it has, without those in the trash.
    pub items: usize,
}

/// An item on a shelf.
#[derive(Debug, Clone, PartialEq)]
pub struct OnShelf {
    pub id: String,
    pub item: BarcodeMatch,
}

/// The order on a shelf. Several may be at one position, so the ID decides between them, and a move
/// goes by the same order as is shown.
const ORDER: &str = "ORDER BY i.position, i.media_item_id";

/// Every shelf, in the detail panel's order, and whether `item` is on it.
pub fn list(conn: &Connection, item: &str) -> rusqlite::Result<Vec<Shelf>> {
    conn.prepare(
        "SELECT s.id, s.name, count(m.id), coalesce(max(m.id = ?1), 0), s.description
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
            description: r.get(4)?,
        })
    })?
    .collect()
}

/// The items on a shelf in order, those on the wishlist too, without those in the trash.
pub fn contents(conn: &Connection, shelf: &str) -> rusqlite::Result<Vec<OnShelf>> {
    conn.prepare(&format!(
        "SELECT m.id, m.title, m.media_type, m.year, m.ownership_status IS 'wishlist'
         FROM shelf_items i
         JOIN shelves s ON s.id = i.shelf_id AND s.deleted = 0
         JOIN media_items m ON m.id = i.media_item_id AND m.deleted = 0
         WHERE i.shelf_id = ?1 AND i.deleted = 0 {ORDER}"
    ))?
    .query_map([shelf], |r| {
        Ok(OnShelf {
            id: r.get(0)?,
            item: BarcodeMatch {
                title: r.get(1)?,
                media_type: r.get(2)?,
                year: r.get(3)?,
                wishlist: r.get(4)?,
            },
        })
    })?
    .collect()
}

/// Makes an empty shelf and returns its ID. The caller refuses an empty name.
pub fn make(
    conn: &mut Connection,
    name: &str,
    description: &str,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let id = make_in(&tx, name, description, now_ms)?;
    tx.commit()?;
    Ok(id)
}

fn make_in(
    tx: &Transaction,
    name: &str,
    description: &str,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let id = uuid::Uuid::now_v7().to_string();
    let description = Some(description.trim()).filter(|text| !text.is_empty());
    change_in(
        tx,
        "INSERT INTO shelves (id, name, description, updated_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, name.trim(), description, now_ms],
        Entity::Shelf,
        &id,
        Operation::Insert,
        now_ms,
    )?;
    Ok(id)
}

/// Returns false (and logs nothing) if the shelf has that name already, or is gone.
pub fn rename(
    conn: &mut Connection,
    shelf: &str,
    name: &str,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE shelves SET name = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = 0 AND name <> ?2",
        params![shelf, name.trim(), now_ms],
        Entity::Shelf,
        shelf,
        Operation::Update,
        now_ms,
    )
}

/// Marks a shelf as deleted, and not what is on it, as MyMediaScanner does. Returns false (and logs
/// nothing) if it is gone already.
pub fn delete(conn: &mut Connection, shelf: &str, now_ms: i64) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE shelves SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
        params![shelf, now_ms],
        Entity::Shelf,
        shelf,
        Operation::Delete,
        now_ms,
    )
}

/// Moves an item to before another on the same shelf, or to the end, and numbers the shelf 0, 1, 2…
/// Only what gets another number is written and logged. Returns false (and writes nothing) if that
/// changes no order that is shown, or if the shelf, the item or the other isn't there.
///
/// An item in the trash keeps its place among the others, and comes back to it. MyMediaScanner takes
/// it off the shelf here, because the order it writes is the one it shows.
pub fn move_to(
    conn: &mut Connection,
    shelf: &str,
    item: &str,
    before: Option<&str>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let shown: Vec<_> = contents(&tx, shelf)?.into_iter().map(|i| i.id).collect();
    let is_there = |id: &str| shown.iter().any(|shown| shown == id);
    if !is_there(item) || before.is_some_and(|id| id == item || !is_there(id)) {
        return Ok(false);
    }
    let next = shown.iter().skip_while(|id| *id != item).nth(1);
    if next.map(String::as_str) == before {
        return Ok(false);
    }
    let mut rows = tx
        .prepare(&format!(
            "SELECT i.media_item_id, i.position FROM shelf_items i
             WHERE i.shelf_id = ?1 AND i.deleted = 0 {ORDER}"
        ))?
        .query_map([shelf], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
    let place = |rows: &[(String, i64)], id: &str| rows.iter().position(|(row, _)| row == id);
    // Both are on the shelf, as was seen above.
    let moved = rows.remove(place(&rows, item).unwrap_or_default());
    let to = before.and_then(|id| place(&rows, id));
    rows.insert(to.unwrap_or(rows.len()), moved);
    for ((id, old), new) in rows.iter().zip(0..) {
        if *old != new {
            change_in(
                &tx,
                "UPDATE shelf_items SET position = ?3, updated_at = ?4
                 WHERE shelf_id = ?1 AND media_item_id = ?2",
                params![shelf, id, new, now_ms],
                Entity::ShelfItem,
                &format!("{shelf}|{id}"),
                Operation::Update,
                now_ms,
            )?;
        }
    }
    tx.commit()?;
    Ok(true)
}

/// Makes a shelf and puts the item on it. Returns its ID, or `None` (and makes nothing) if the item
/// is gone. The caller refuses an empty name.
pub fn create(
    conn: &mut Connection,
    name: &str,
    item: &str,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let tx = conn.transaction()?;
    let id = make_in(&tx, name, "", now_ms)?;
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
