//! What an item belongs to and what was recorded of it: tags, shelves, location, series, purchase,
//! progress and loans, as the detail panel shows them. Only reading; see record 0007.

use rusqlite::{Connection, OptionalExtension};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Organised {
    pub tags: Vec<String>,
    /// The names of the shelves it is on, in the shelves' own order.
    pub shelves: Vec<String>,
    /// The path to its location, from the outermost. Empty if the location isn't there any more.
    pub location: Option<Vec<String>>,
    pub series: Option<InSeries>,
    /// As stored: `mint`, `nearMint`, `good`, `fair` or `poor`.
    pub condition: Option<String>,
    pub price_paid: Option<f64>,
    pub retailer: Option<String>,
    pub acquired_at: Option<i64>,
    pub current_value: Option<f64>,
    pub current_value_as_of: Option<i64>,
    pub progress_current: Option<i64>,
    pub progress_total: Option<i64>,
    /// As stored: `page`, `chapter`, `episode` or `minute`.
    pub progress_unit: Option<String>,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    /// The latest first.
    pub loans: Vec<Loan>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InSeries {
    pub name: String,
    pub position: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Loan {
    /// A deleted borrower is still named. `None` if there is no such borrower at all.
    pub borrower: Option<String>,
    pub lent_at: i64,
    pub due_at: Option<i64>,
    pub returned_at: Option<i64>,
}

/// Reads it for an item that is there.
pub(crate) fn read(conn: &Connection, id: &str) -> rusqlite::Result<Organised> {
    let (mut organised, location) = conn.query_row(
        "SELECT condition, price_paid, retailer, acquired_at, current_value, current_value_as_of,
                progress_current, progress_total, progress_unit, started_at, completed_at,
                location_id, s.name, series_position, s.total_count
         FROM media_items m LEFT JOIN series s ON s.id = m.series_id AND s.deleted = 0
         WHERE m.id = ?1",
        [id],
        |r| {
            let series = match r.get::<_, Option<String>>(12)? {
                Some(name) => Some(InSeries {
                    name,
                    position: r.get(13)?,
                    total: r.get(14)?,
                }),
                None => None,
            };
            let organised = Organised {
                condition: r.get(0)?,
                price_paid: r.get(1)?,
                retailer: r.get::<_, Option<String>>(2)?.filter(|r| !r.is_empty()),
                acquired_at: r.get(3)?,
                current_value: r.get(4)?,
                current_value_as_of: r.get(5)?,
                progress_current: r.get(6)?,
                progress_total: r.get(7)?,
                progress_unit: r.get(8)?,
                started_at: r.get(9)?,
                completed_at: r.get(10)?,
                series,
                ..Organised::default()
            };
            Ok((organised, r.get::<_, Option<String>>(11)?))
        },
    )?;
    let names = |sql: &str| -> rusqlite::Result<Vec<String>> {
        conn.prepare(sql)?.query_map([id], |r| r.get(0))?.collect()
    };
    organised.tags = names(
        "SELECT t.name FROM media_item_tags i JOIN tags t ON t.id = i.tag_id
         WHERE i.media_item_id = ?1 AND i.deleted = 0 AND t.deleted = 0
         ORDER BY t.name COLLATE NOCASE, t.id",
    )?;
    organised.shelves = names(
        "SELECT s.name FROM shelf_items i JOIN shelves s ON s.id = i.shelf_id
         WHERE i.media_item_id = ?1 AND i.deleted = 0 AND s.deleted = 0
         ORDER BY s.sort_order, s.name COLLATE NOCASE, s.id",
    )?;
    organised.location = location.map(|id| path(conn, &id)).transpose()?;
    organised.loans = conn
        .prepare(
            "SELECT b.name, l.lent_at, l.due_at, l.returned_at
             FROM loans l LEFT JOIN borrowers b ON b.id = l.borrower_id
             WHERE l.media_item_id = ?1 AND l.deleted = 0 ORDER BY l.lent_at DESC, l.id",
        )?
        .query_map([id], |r| {
            Ok(Loan {
                borrower: r.get(0)?,
                lent_at: r.get(1)?,
                due_at: r.get(2)?,
                returned_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(organised)
}

/// The names from the outermost location to this one. A deleted one above it is left out, as in the
/// tree (`locations::list`), but its own is named even if deleted, because the item still says so.
/// MyMediaScanner would follow a circle for ever; here a circle ends where it closes.
fn path(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let mut location =
        conn.prepare("SELECT name, parent_id, deleted <> 0 FROM locations WHERE id = ?1")?;
    let (mut names, mut seen) = (Vec::new(), Vec::new());
    let mut next = Some(id.to_string());
    while let Some(id) = next.take().filter(|id| !seen.contains(id)) {
        let found = location
            .query_row([&id], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, bool>(2)?))
            })
            .optional()?;
        if let Some((name, parent, deleted)) = found {
            if !deleted || seen.is_empty() {
                names.insert(0, name);
            }
            next = parent;
        }
        seen.push(id);
    }
    Ok(names)
}
