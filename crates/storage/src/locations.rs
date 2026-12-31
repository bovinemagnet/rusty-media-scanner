//! Where things are: a tree of places (room, shelf, box, slot). An item is in one or in none. See
//! record 0007.
//!
//! Nothing is ever removed from the table: a deleted place stays as a marked row, as in
//! MyMediaScanner. An imported library may have live places below deleted ones, and even places that
//! contain each other. The tree has every live one all the same.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, params};

use crate::sync_log::{Entity, Operation, change_in, logged_change};

/// A live place, as the tree has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub id: String,
    /// Two may have the same name.
    pub name: String,
    /// The live place it is in.
    pub parent: Option<String>,
    /// How many places it is in.
    pub depth: usize,
    /// How many items are in it and not in a place below it, without those in the trash.
    pub items: usize,
}

/// What came of moving a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    Done,
    /// The other is the place itself, or is somewhere in it.
    Inside,
    /// One of them isn't there any more.
    Gone,
}

struct Row {
    id: String,
    parent: Option<String>,
    name: String,
    deleted: bool,
}

/// Every live place, each followed by those in it. Places side by side have their own order, then
/// their names'.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Location>> {
    let rows = conn
        .prepare(
            "SELECT id, parent_id, name, deleted <> 0 FROM locations
             ORDER BY sort_order, name COLLATE NOCASE, id",
        )?
        .query_map([], |r| {
            Ok(Row {
                id: r.get(0)?,
                parent: r.get(1)?,
                name: r.get(2)?,
                deleted: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let items = conn
        .prepare(
            "SELECT location_id, count(*) FROM media_items
             WHERE location_id IS NOT NULL AND deleted = 0 GROUP BY location_id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<String, u32>>>()?;
    let parents = live_parents(&rows);
    let mut inside = vec![Vec::new(); rows.len()];
    let mut next = Vec::new();
    // Backwards, because the last of `next` is taken first.
    for ix in (0..rows.len()).rev().filter(|ix| !rows[*ix].deleted) {
        match parents[ix] {
            Some(parent) => inside[parent].push(ix),
            None => next.push((ix, 0)),
        }
    }
    let mut listed = Vec::new();
    while let Some((ix, depth)) = next.pop() {
        let row = &rows[ix];
        listed.push(Location {
            id: row.id.clone(),
            name: row.name.clone(),
            parent: parents[ix].map(|parent| rows[parent].id.clone()),
            depth,
            items: items.get(&row.id).map_or(0, |count| *count as usize),
        });
        next.extend(inside[ix].iter().map(|ix| (*ix, depth + 1)));
    }
    Ok(listed)
}

/// For each live row the nearest live one above it. A circle is opened at the member with the first
/// ID, because it would have no way in otherwise.
fn live_parents(rows: &[Row]) -> Vec<Option<usize>> {
    let places: HashMap<_, _> = rows
        .iter()
        .zip(0..)
        .map(|(row, ix)| (&row.id, ix))
        .collect();
    let above = |ix: usize| places.get(rows[ix].parent.as_ref()?).copied();
    let mut parents: Vec<Option<usize>> = (0..rows.len())
        .map(|ix| {
            let (mut next, mut seen) = (above(ix), HashSet::new());
            while let Some(up) = next.filter(|up| rows[*up].deleted) {
                next = above(up).filter(|_| seen.insert(up));
            }
            next
        })
        .collect();
    // Which walk upwards came past a row. One that comes past itself is in a circle.
    let mut walks = vec![None; rows.len()];
    for start in 0..rows.len() {
        let mut next = Some(start);
        while let Some(ix) = next {
            if walks[ix] == Some(start) {
                let (mut first, mut member) = (ix, parents[ix]);
                while let Some(at) = member.filter(|at| *at != ix) {
                    if rows[at].id < rows[first].id {
                        first = at;
                    }
                    member = parents[at];
                }
                parents[first] = None;
            }
            next = parents[ix].filter(|_| walks[ix].is_none());
            walks[ix] = Some(start);
        }
    }
    parents
}

/// Makes a place, in `parent` or at the top. Returns its ID, or `None` (and makes nothing) if the
/// parent is gone. The caller refuses an empty name, here and for `rename`.
pub fn make(
    conn: &mut Connection,
    name: &str,
    parent: Option<&str>,
    now_ms: i64,
) -> rusqlite::Result<Option<String>> {
    let id = uuid::Uuid::now_v7().to_string();
    let made = logged_change(
        conn,
        "INSERT INTO locations (id, parent_id, name, updated_at) SELECT ?1, ?2, ?3, ?4
         WHERE ?2 IS NULL OR EXISTS (SELECT 1 FROM locations WHERE id = ?2 AND deleted = 0)",
        params![id, parent, name.trim(), now_ms],
        Entity::Location,
        &id,
        Operation::Insert,
        now_ms,
    )?;
    Ok(made.then_some(id))
}

/// Nothing is written or logged if the place has that name already. Returns false if it is gone.
pub fn rename(
    conn: &mut Connection,
    location: &str,
    name: &str,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    change_in(
        &tx,
        "UPDATE locations SET name = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = 0 AND name <> ?2",
        params![location, name.trim(), now_ms],
        Entity::Location,
        location,
        Operation::Update,
        now_ms,
    )?;
    let is_there = "SELECT EXISTS (SELECT 1 FROM locations WHERE id = ?1 AND deleted = 0)";
    let is_there = tx.query_row(is_there, [location], |r| r.get(0))?;
    tx.commit()?;
    Ok(is_there)
}

/// Puts a place, with all that is in it, into `parent` or at the top. Nothing is written or logged if
/// it is there already.
pub fn move_to(
    conn: &mut Connection,
    location: &str,
    parent: Option<&str>,
    now_ms: i64,
) -> rusqlite::Result<Moved> {
    let tx = conn.transaction()?;
    let listed = list(&tx)?;
    let places: HashMap<_, _> = (listed.iter())
        .map(|place| (place.id.as_str(), place.parent.as_deref()))
        .collect();
    let is_there = |id: &str| places.contains_key(id);
    if !is_there(location) || parent.is_some_and(|id| !is_there(id)) {
        return Ok(Moved::Gone);
    }
    let (mut next, mut top) = (parent, None);
    while let Some(id) = next {
        if id == location {
            return Ok(Moved::Inside);
        }
        top = next;
        next = places[id];
    }
    // The top of an imported circle has a parent all the same. If that leads to the place that is
    // moved, the circle would go on, around the new parent.
    if let Some(top) = top {
        change_in(
            &tx,
            "UPDATE locations SET parent_id = NULL, updated_at = ?3
             WHERE id = ?1 AND ?2 IN (
                 WITH RECURSIVE above(id) AS (
                     SELECT parent_id FROM locations WHERE id = ?1
                     UNION SELECT l.parent_id FROM locations l JOIN above ON l.id = above.id
                 ) SELECT id FROM above WHERE id IS NOT NULL)",
            params![top, location, now_ms],
            Entity::Location,
            top,
            Operation::Update,
            now_ms,
        )?;
    }
    set_parent(&tx, location, parent, now_ms)?;
    tx.commit()?;
    Ok(Moved::Done)
}

/// Marks a place as deleted. The places in it move up to where it was, and its items have none any
/// more, those in the trash too: MyMediaScanner leaves both as they are, and shows the places nowhere.
/// Returns false (and logs nothing) if it is gone already.
pub fn delete(conn: &mut Connection, location: &str, now_ms: i64) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let listed = list(&tx)?;
    let Some(place) = listed.iter().find(|place| place.id == location) else {
        return Ok(false);
    };
    for inside in listed
        .iter()
        .filter(|l| l.parent.as_deref() == Some(location))
    {
        set_parent(&tx, &inside.id, place.parent.as_deref(), now_ms)?;
    }
    let items = tx
        .prepare("SELECT id FROM media_items WHERE location_id = ?1 ORDER BY id")?
        .query_map([location], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for item in items {
        change_in(
            &tx,
            "UPDATE media_items SET location_id = NULL, updated_at = ?2 WHERE id = ?1",
            params![item, now_ms],
            Entity::MediaItem,
            &item,
            Operation::Update,
            now_ms,
        )?;
    }
    change_in(
        &tx,
        "UPDATE locations SET deleted = 1, updated_at = ?2 WHERE id = ?1",
        params![location, now_ms],
        Entity::Location,
        location,
        Operation::Delete,
        now_ms,
    )?;
    tx.commit()?;
    Ok(true)
}

/// Puts an item in a place, or in none. Nothing is written or logged if it is there already. Returns
/// false if either is gone.
pub fn put(
    conn: &mut Connection,
    item: &str,
    location: Option<&str>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let changed = change_in(
        &tx,
        "UPDATE media_items SET location_id = ?2, updated_at = ?3
         WHERE id = ?1 AND deleted = 0 AND location_id IS NOT ?2
           AND (?2 IS NULL OR EXISTS (SELECT 1 FROM locations WHERE id = ?2 AND deleted = 0))",
        params![item, location, now_ms],
        Entity::MediaItem,
        item,
        Operation::Update,
        now_ms,
    )?;
    let is_there = "SELECT EXISTS (SELECT 1 FROM media_items
                    WHERE id = ?1 AND deleted = 0 AND location_id IS ?2)";
    let is_there = tx.query_row(is_there, params![item, location], |r| r.get(0))?;
    tx.commit()?;
    Ok(changed || is_there)
}

/// The place that an item says it is in, which may be gone.
pub fn of_item(conn: &Connection, item: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT location_id FROM media_items WHERE id = ?1",
        [item],
        |r| r.get(0),
    )
}

fn set_parent(
    tx: &rusqlite::Transaction,
    location: &str,
    parent: Option<&str>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    change_in(
        tx,
        "UPDATE locations SET parent_id = ?2, updated_at = ?3 WHERE id = ?1 AND parent_id IS NOT ?2",
        params![location, parent, now_ms],
        Entity::Location,
        location,
        Operation::Update,
        now_ms,
    )
}
