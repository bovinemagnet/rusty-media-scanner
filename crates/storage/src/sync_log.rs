//! The outbound change log (`sync_log`), written in the same transaction as each local change.
//!
//! Payload format: `tests/fixtures/flutter-golden/sync/wire.json`. A payload is a JSON snapshot of
//! the row, keyed by column name in the order MyMediaScanner writes it, without `media_items.synced_at`.
//! JSON text columns stay strings inside the payload. Deletes carry the full row with `deleted = 1`.

use rusqlite::{Connection, Params, Transaction};

/// The entity types MyMediaScanner logs. Other tables (rips, playlists, batches, caches, TMDB) are not logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    MediaItem,
    Series,
    Location,
    Tag,
    MediaItemTag,
    Shelf,
    ShelfItem,
    Borrower,
    Loan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Insert,
    Update,
    Delete,
}

impl Entity {
    pub const ALL: [Entity; 9] = [
        Entity::MediaItem,
        Entity::Series,
        Entity::Location,
        Entity::Tag,
        Entity::MediaItemTag,
        Entity::Shelf,
        Entity::ShelfItem,
        Entity::Borrower,
        Entity::Loan,
    ];

    /// The `entity_type` string in `sync_log`.
    pub fn entity_type(self) -> &'static str {
        self.spec().0
    }

    /// (entity type, table, key columns joined into `entity_id` with `|`, payload keys in MyMediaScanner's order).
    /// The key orders come from the payloads MyMediaScanner wrote into the schema-26 fixture.
    fn spec(
        self,
    ) -> (
        &'static str,
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    ) {
        match self {
            Entity::MediaItem => (
                "media_item",
                "media_items",
                &["id"],
                &[
                    "id",
                    "barcode",
                    "barcode_type",
                    "media_type",
                    "title",
                    "subtitle",
                    "description",
                    "cover_url",
                    "year",
                    "publisher",
                    "format",
                    "genres",
                    "extra_metadata",
                    "source_apis",
                    "user_rating",
                    "user_review",
                    "critic_score",
                    "critic_source",
                    "ownership_status",
                    "condition",
                    "price_paid",
                    "acquired_at",
                    "retailer",
                    "current_value",
                    "current_value_as_of",
                    "location_id",
                    "series_id",
                    "series_position",
                    "progress_current",
                    "progress_total",
                    "progress_unit",
                    "started_at",
                    "completed_at",
                    "consumed",
                    "date_added",
                    "date_scanned",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::Series => (
                "series",
                "series",
                &["id"],
                &[
                    "id",
                    "external_id",
                    "name",
                    "media_type",
                    "source",
                    "total_count",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::Location => (
                "location",
                "locations",
                &["id"],
                &[
                    "id",
                    "parent_id",
                    "name",
                    "sort_order",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::Tag => (
                "tag",
                "tags",
                &["id"],
                &["id", "name", "colour", "updated_at", "deleted"],
            ),
            Entity::MediaItemTag => (
                "media_item_tag",
                "media_item_tags",
                &["media_item_id", "tag_id"],
                &["media_item_id", "tag_id", "updated_at", "deleted"],
            ),
            Entity::Shelf => (
                "shelf",
                "shelves",
                &["id"],
                &[
                    "id",
                    "name",
                    "description",
                    "sort_order",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::ShelfItem => (
                "shelf_item",
                "shelf_items",
                &["shelf_id", "media_item_id"],
                &[
                    "shelf_id",
                    "media_item_id",
                    "position",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::Borrower => (
                "borrower",
                "borrowers",
                &["id"],
                &[
                    "id",
                    "name",
                    "email",
                    "phone",
                    "notes",
                    "updated_at",
                    "deleted",
                ],
            ),
            Entity::Loan => (
                "loan",
                "loans",
                &["id"],
                &[
                    "id",
                    "media_item_id",
                    "borrower_id",
                    "lent_at",
                    "returned_at",
                    "due_at",
                    "notes",
                    "updated_at",
                    "deleted",
                ],
            ),
        }
    }
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Operation::Insert => "insert",
            Operation::Update => "update",
            Operation::Delete => "delete",
        }
    }
}

/// Builds the payload for one row from the database, as MyMediaScanner would write it.
///
/// One exception copies a MyMediaScanner quirk: removing a shelf item logs `position` 0
/// (`ShelfRepositoryImpl.removeItem` builds that payload by hand), while the row keeps its position.
///
/// SQLite's `json_object` renders the row: TEXT stays a string (so JSON text columns nest as strings,
/// as in Flutter), INTEGER and REAL become numbers and NULL becomes `null`, without escaping non-ASCII.
pub fn payload(
    conn: &Connection,
    entity: Entity,
    entity_id: &str,
    operation: Operation,
) -> rusqlite::Result<String> {
    let (_, table, key_columns, keys) = entity.spec();
    // Every identifier below is a constant from `spec`, never input.
    let fields = keys
        .iter()
        .map(|&k| match (entity, operation, k) {
            (Entity::ShelfItem, Operation::Delete, "position") => format!("'{k}', 0"),
            _ => format!("'{k}', \"{k}\""),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let filter = key_columns
        .iter()
        .map(|k| format!("\"{k}\" = ?"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let parts: Vec<&str> = entity_id.splitn(key_columns.len(), '|').collect();
    if parts.len() != key_columns.len() {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    conn.query_row(
        &format!("SELECT json_object({fields}) FROM \"{table}\" WHERE {filter}"),
        rusqlite::params_from_iter(parts),
        |r| r.get(0),
    )
}

/// Runs one statement and, if it changed a row, logs that change, in a single transaction.
/// Returns false (and logs nothing) when no row changed. Every logged local mutation goes through here,
/// or through `change_in`, so none can commit without its `sync_log` entry.
pub fn logged_change(
    conn: &mut Connection,
    sql: &str,
    params: impl Params,
    entity: Entity,
    entity_id: &str,
    operation: Operation,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let changed = change_in(&tx, sql, params, entity, entity_id, operation, now_ms)?;
    tx.commit()?;
    Ok(changed)
}

/// `logged_change` as one step of a transaction that has several.
pub(crate) fn change_in(
    tx: &Transaction,
    sql: &str,
    params: impl Params,
    entity: Entity,
    entity_id: &str,
    operation: Operation,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    if tx.execute(sql, params)? == 0 {
        return Ok(false);
    }
    record_change(tx, entity, entity_id, operation, now_ms)?;
    Ok(true)
}

/// Appends a change to `sync_log`. Call inside the transaction that made the change.
pub fn record_change(
    conn: &Connection,
    entity: Entity,
    entity_id: &str,
    operation: Operation,
    now_ms: i64,
) -> rusqlite::Result<()> {
    let payload = payload(conn, entity, entity_id, operation)?;
    conn.execute(
        "INSERT INTO sync_log (id, entity_type, entity_id, operation, payload_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (uuid::Uuid::now_v7().to_string(), entity.entity_type(), entity_id, operation.as_str(), payload, now_ms),
    )?;
    Ok(())
}
