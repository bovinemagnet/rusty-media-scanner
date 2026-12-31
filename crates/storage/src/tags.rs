//! Tags: making, assigning, removing, renaming and deleting them. See record 0007.
//!
//! Nothing is ever removed from the tables: a deleted tag and a removed assignment stay as marked
//! rows, as in MyMediaScanner, so that other devices hear of it. No two tags may have the same
//! name, a deleted one included. Names are compared exactly.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::sync_log::{Entity, Operation, change_in, logged_change};

#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub id: String,
    pub name: String,
    /// Whether the item that was asked about has it.
    pub on_item: bool,
    /// How many items have it, without those in the trash.
    pub items: usize,
}

/// What came of renaming a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    Done,
    /// Another tag has the name.
    Taken,
    /// A deleted tag has it. `add` would bring that one back.
    TakenByDeleted,
    /// There is no such tag any more.
    Gone,
}

/// Every tag, by name, and whether `item` has it.
pub fn list(conn: &Connection, item: &str) -> rusqlite::Result<Vec<Tag>> {
    conn.prepare(
        "SELECT t.id, t.name, count(m.id), coalesce(max(m.id = ?1), 0)
         FROM tags t
         LEFT JOIN media_item_tags i ON i.tag_id = t.id AND i.deleted = 0
         LEFT JOIN media_items m ON m.id = i.media_item_id AND m.deleted = 0
         WHERE t.deleted = 0 GROUP BY t.id ORDER BY t.name COLLATE NOCASE, t.id",
    )?
    .query_map([item], |r| {
        Ok(Tag {
            id: r.get(0)?,
            name: r.get(1)?,
            items: r.get::<_, u32>(2)? as usize,
            on_item: r.get(3)?,
        })
    })?
    .collect()
}

/// Every tag's ID and name, by name.
pub fn names(conn: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    conn.prepare("SELECT id, name FROM tags WHERE deleted = 0 ORDER BY name COLLATE NOCASE, id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// The IDs of the tags of every item that has any.
pub(crate) fn by_item(conn: &Connection) -> rusqlite::Result<HashMap<String, Vec<String>>> {
    let mut tags: HashMap<String, Vec<String>> = HashMap::new();
    let mut read = conn.prepare(
        "SELECT i.media_item_id, i.tag_id FROM media_item_tags i JOIN tags t ON t.id = i.tag_id
         WHERE i.deleted = 0 AND t.deleted = 0 ORDER BY i.media_item_id, i.tag_id",
    )?;
    let mut rows = read.query([])?;
    while let Some(row) = rows.next()? {
        tags.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(tags)
}

/// Puts the tag with this name on an item, and makes it first if there is none. A deleted tag with
/// the name comes back, without the items it was on. Returns the tag's ID, or `None` (and makes
/// nothing) if the item is gone. The caller refuses an empty name, here and for `rename`.
pub fn add(
    conn: &mut Connection,
    name: &str,
    item: &str,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let name = name.trim();
    let tx = conn.transaction()?;
    let is_there = "SELECT EXISTS (SELECT 1 FROM media_items WHERE id = ?1 AND deleted = 0)";
    if !tx.query_row(is_there, [item], |r| r.get::<_, bool>(0))? {
        return Ok(None);
    }
    let id = match named(&tx, name)? {
        Some((id, false)) => id,
        Some((id, true)) => {
            bring_back(&tx, &id, item, now_ms)?;
            id
        }
        None => {
            let id = uuid::Uuid::now_v7().to_string();
            change_in(
                &tx,
                "INSERT INTO tags (id, name, updated_at) VALUES (?1, ?2, ?3)",
                params![id, name, now_ms],
                Entity::Tag,
                &id,
                Operation::Insert,
                now_ms,
            )?;
            id
        }
    };
    assign_in(&tx, &id, item, now_ms)?;
    tx.commit()?;
    Ok(Some(id))
}

/// Puts a tag on an item. Returns false (and logs nothing) if it has it already, or if either is gone.
pub fn assign(conn: &mut Connection, tag: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let changed = assign_in(&tx, tag, item, now_ms)?;
    tx.commit()?;
    Ok(changed)
}

/// Takes a tag off an item. Returns false (and logs nothing) if the item doesn't have it.
pub fn remove(conn: &mut Connection, tag: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let changed = remove_in(&tx, tag, item, now_ms)?;
    tx.commit()?;
    Ok(changed)
}

pub fn rename(
    conn: &mut Connection,
    tag: &str,
    name: &str,
    now_ms: i64,
) -> rusqlite::Result<Renamed> {
    let name = name.trim();
    let tx = conn.transaction()?;
    let is_live = "SELECT EXISTS (SELECT 1 FROM tags WHERE id = ?1 AND deleted = 0)";
    if !tx.query_row(is_live, [tag], |r| r.get::<_, bool>(0))? {
        return Ok(Renamed::Gone);
    }
    match named(&tx, name)? {
        Some((id, _)) if id == tag => return Ok(Renamed::Done),
        Some((_, false)) => return Ok(Renamed::Taken),
        Some((_, true)) => return Ok(Renamed::TakenByDeleted),
        None => {}
    }
    change_in(
        &tx,
        "UPDATE tags SET name = ?2, updated_at = ?3 WHERE id = ?1",
        params![tag, name, now_ms],
        Entity::Tag,
        tag,
        Operation::Update,
        now_ms,
    )?;
    tx.commit()?;
    Ok(Renamed::Done)
}

/// Marks a tag as deleted. As in MyMediaScanner, its assignments stay as they are, and nothing
/// shows them. Returns false (and logs nothing) if it is gone already.
pub fn delete(conn: &mut Connection, tag: &str, now_ms: i64) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE tags SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0",
        params![tag, now_ms],
        Entity::Tag,
        tag,
        Operation::Delete,
        now_ms,
    )
}

/// The tag with this name, and whether it is deleted.
fn named(tx: &Transaction, name: &str) -> rusqlite::Result<Option<(String, bool)>> {
    tx.query_row(
        "SELECT id, deleted <> 0 FROM tags WHERE name = ?1",
        [name],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Deleting a tag left it on its items, so it is taken off them first. `item` is about to have it, and
/// keeps it: another device couldn't tell which came last of a removal and an assignment at one time.
fn bring_back(tx: &Transaction, tag: &str, item: &str, now_ms: i64) -> rusqlite::Result<()> {
    let items: Vec<String> = tx
        .prepare(
            "SELECT media_item_id FROM media_item_tags
             WHERE tag_id = ?1 AND media_item_id <> ?2 AND deleted = 0 ORDER BY media_item_id",
        )?
        .query_map([tag, item], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for item in items {
        remove_in(tx, tag, &item, now_ms)?;
    }
    change_in(
        tx,
        "UPDATE tags SET deleted = 0, updated_at = ?2 WHERE id = ?1",
        params![tag, now_ms],
        Entity::Tag,
        tag,
        Operation::Update,
        now_ms,
    )?;
    Ok(())
}

fn assign_in(tx: &Transaction, tag: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    change_in(
        tx,
        "INSERT INTO media_item_tags (media_item_id, tag_id, updated_at, deleted)
         SELECT m.id, t.id, ?3, 0 FROM media_items m, tags t
         WHERE m.id = ?1 AND m.deleted = 0 AND t.id = ?2 AND t.deleted = 0
         ON CONFLICT (media_item_id, tag_id)
         DO UPDATE SET deleted = 0, updated_at = excluded.updated_at WHERE deleted <> 0",
        params![item, tag, now_ms],
        Entity::MediaItemTag,
        &format!("{item}|{tag}"),
        Operation::Insert,
        now_ms,
    )
}

fn remove_in(tx: &Transaction, tag: &str, item: &str, now_ms: i64) -> rusqlite::Result<bool> {
    change_in(
        tx,
        "UPDATE media_item_tags SET deleted = 1, updated_at = ?3
         WHERE media_item_id = ?1 AND tag_id = ?2 AND deleted = 0",
        params![item, tag, now_ms],
        Entity::MediaItemTag,
        &format!("{item}|{tag}"),
        Operation::Delete,
        now_ms,
    )
}
