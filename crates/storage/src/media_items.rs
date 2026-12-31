//! Media item repository: each mutation and its `sync_log` entry commit together.

use rusqlite::{Connection, OptionalExtension, ToSql, Transaction, params};
use scanner_domain::barcode;
use scanner_domain::catalogue::{MediaSummary, MediaType, one_decimal};
use scanner_domain::lookup::{Coverless, Found};

use crate::organised::{self, Organised};
use crate::sync_log::{Entity, Operation, logged_change, record_change};
use crate::tags;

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
    pub review: Option<String>,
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
    pub review: Option<String>,
}

/// What the detail panel shows beyond the title and creator, as MyMediaScanner's
/// `collection_detail_panel.dart` words it. Empty text reads as nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemDetails {
    /// On a 0–5 scale; MyMediaScanner sets whole stars, and an import can bring halves.
    pub rating: Option<f64>,
    pub review: Option<String>,
    /// The score, its scale and where it is from.
    pub critic: Option<String>,
    pub description: Option<String>,
    /// Labelled values, in order, without the empty ones.
    pub rows: Vec<(&'static str, String)>,
    /// The services the metadata came from.
    pub sources: Vec<String>,
    pub organised: Organised,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaItemRow {
    pub id: String,
    pub title: String,
    pub media_type: String,
    pub year: Option<i64>,
    pub updated_at: i64,
}

/// A live item that has the barcode, or the title and year, that was looked for.
#[derive(Debug, Clone, PartialEq)]
pub struct BarcodeMatch {
    pub title: String,
    pub media_type: String,
    pub year: Option<i64>,
    pub wishlist: bool,
}

/// Adds an owned item with a new UUID v7 and logs the insert, in one transaction. It is acquired now,
/// as in MyMediaScanner's `SaveMediaItemUseCase`.
pub fn add(conn: &mut Connection, item: &NewMediaItem, now_ms: i64) -> rusqlite::Result<String> {
    insert(conn, item, None, false, now_ms)
}

/// Adds an item, and what a service `found` of it that the form doesn't show. An item for the wishlist
/// isn't acquired. The item, its series and their log entries are saved together or not at all.
fn insert(
    conn: &mut Connection,
    item: &NewMediaItem,
    found: Option<&Found>,
    wishlist: bool,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let id = insert_in(&tx, item, found, wishlist, now_ms)?;
    tx.commit()?;
    Ok(id)
}

/// [`insert`] as a part of a transaction that does more.
pub(crate) fn insert_in(
    tx: &Transaction,
    item: &NewMediaItem,
    found: Option<&Found>,
    wishlist: bool,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let id = uuid::Uuid::now_v7().to_string();
    let list = |texts: &[String]| serde_json::to_string(texts).expect("texts are always JSON");
    let series = match found.map(|found| (&found.series_id, &found.series_name)) {
        Some((Some(external_id), Some(name))) if !name.is_empty() => {
            Some(series(tx, external_id, name, &item.media_type, now_ms)?)
        }
        _ => None,
    };
    tx.execute(
        "INSERT INTO media_items (id, barcode, barcode_type, media_type, title, subtitle, year, publisher, format, description, extra_metadata, user_review, date_added, date_scanned, updated_at, acquired_at, ownership_status, cover_url, genres, source_apis, series_id, critic_score, critic_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, iif(?11 IS NULL, ?14, json_set(?14, '$.resolution', ?11)), ?12, ?13, ?13, ?13, iif(?15, NULL, ?13), iif(?15, 'wishlist', 'owned'), ?16, ?17, ?18, ?19, ?20, ?21)",
        params![
            id, item.barcode, item.barcode_type, item.media_type, item.title, item.subtitle, item.year, item.publisher, item.format, item.description, item.resolution, item.review, now_ms,
            found.map_or("{}", |found| &found.extra_metadata),
            wishlist,
            found.and_then(|found| found.cover_url.as_ref()),
            list(found.map_or(&[], |found| &found.genres)),
            list(found.map_or(&[], |found| &found.sources)),
            series,
            found.and_then(|found| found.critic_score),
            found.and_then(|found| found.critic_source.as_ref()),
        ],
    )?;
    record_change(tx, Entity::MediaItem, &id, Operation::Insert, now_ms)?;
    Ok(id)
}

/// The ID of the series that a service knows by `external_id`, added if there is none. One that was
/// deleted comes back: its `external_id` is still taken, which stops MyMediaScanner from saving. One
/// that is already so is left alone, while MyMediaScanner writes and logs it each time.
fn series(
    conn: &Connection,
    external_id: &str,
    name: &str,
    media_type: &str,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let new = uuid::Uuid::now_v7().to_string();
    let source = external_id.split_once(':').map_or("", |(source, _)| source);
    let source = if source.is_empty() { "unknown" } else { source };
    let changed = conn.execute(
        "INSERT INTO series (id, external_id, name, media_type, source, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (external_id) DO UPDATE SET name = excluded.name,
             media_type = excluded.media_type, source = excluded.source,
             updated_at = excluded.updated_at, deleted = 0
         WHERE deleted != 0 OR (name, media_type, source)
             IS NOT (excluded.name, excluded.media_type, excluded.source)",
        params![new, external_id, name, media_type, source, now_ms],
    )? > 0;
    let id: String = conn.query_row(
        "SELECT id FROM series WHERE external_id = ?1",
        [external_id],
        |row| row.get(0),
    )?;
    if changed {
        let operation = if id == new {
            Operation::Insert
        } else {
            Operation::Update
        };
        record_change(conn, Entity::Series, &id, operation, now_ms)?;
    }
    Ok(id)
}

/// Adds an item the user typed in, with the barcode MyMediaScanner makes up for one
/// (`ManualAddScreen`): unique, and recognisable as made up.
pub fn add_by_hand(
    conn: &mut Connection,
    item: &ItemMetadata,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let barcode = format!("MANUAL-{}", uuid::Uuid::now_v7());
    add(conn, &new_item(item, barcode, "MANUAL"), now_ms)
}

/// Adds an item the user filled in, or checked, for a barcode that was typed or scanned.
pub fn add_scanned(
    conn: &mut Connection,
    item: &ItemMetadata,
    barcode: &str,
    found: Option<&Found>,
    wishlist: bool,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let barcode = barcode::canonicalise(barcode);
    let barcode_type = barcode::detect(&barcode).name();
    let item = new_item(item, barcode, barcode_type);
    insert(conn, &item, found, wishlist, now_ms)
}

fn new_item(item: &ItemMetadata, barcode: String, barcode_type: &str) -> NewMediaItem {
    let item = item.clone();
    NewMediaItem {
        barcode,
        barcode_type: barcode_type.into(),
        media_type: item.media_type,
        title: item.title,
        subtitle: item.subtitle,
        year: item.year,
        description: item.description,
        publisher: item.publisher,
        format: item.format,
        resolution: item.resolution,
        review: item.review,
    }
}

/// A live item's form fields, or `None` if there is no such item.
pub fn metadata(conn: &Connection, id: &str) -> rusqlite::Result<Option<ItemMetadata>> {
    conn.query_row(
        "SELECT media_type, title, subtitle, description, year, publisher, format,
                CASE WHEN json_valid(extra_metadata)
                     THEN iif(json_type(extra_metadata, '$.resolution') = 'text',
                              json_extract(extra_metadata, '$.resolution'), NULL) END,
                user_review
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
                review: r.get(8)?,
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
    let fields: [(&str, &dyn ToSql, bool); 9] = [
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
        (
            "user_review = ?",
            &after.review,
            after.review != before.review,
        ),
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

/// Sets or removes a live item's rating and logs the update with the full row. Returns false (and logs
/// nothing) if the item is gone.
pub fn rate(
    conn: &mut Connection,
    id: &str,
    rating: Option<f64>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE media_items SET user_rating = ?1, updated_at = ?2 WHERE id = ?3 AND deleted = 0",
        params![rating, now_ms, id],
        Entity::MediaItem,
        id,
        Operation::Update,
        now_ms,
    )
}

/// A live item's details, or `None` if there is no such item.
pub fn details(conn: &Connection, id: &str) -> rusqlite::Result<Option<ItemDetails>> {
    let details = conn.query_row(
        "SELECT user_rating, user_review, critic_score, critic_source, description, format,
                publisher, year, barcode, barcode_type, genres, media_type, extra_metadata, source_apis
         FROM media_items WHERE id = ?1 AND deleted = 0",
        [id],
        |r| {
            let text = |ix| -> rusqlite::Result<Option<String>> {
                Ok(r.get::<_, Option<String>>(ix)?
                    .filter(|text| !text.is_empty()))
            };
            let barcode = format!("{} ({})", r.get::<_, String>(8)?, r.get::<_, String>(9)?);
            let mut rows = vec![
                ("Format", text(5)?),
                ("Publisher", text(6)?),
                ("Year", r.get::<_, Option<i64>>(7)?.map(|year| year.to_string())),
                ("Barcode", Some(barcode)),
                ("Genres", Some(string_list(&r.get::<_, String>(10)?).join(", "))),
            ];
            rows.extend(type_fields(
                MediaType::from_stored(&r.get::<_, String>(11)?),
                &r.get::<_, String>(12)?,
            ));
            let source = text(3)?;
            Ok(ItemDetails {
                rating: r.get(0)?,
                review: text(1)?,
                critic: r
                    .get::<_, Option<f64>>(2)?
                    .map(|score| critic_label(score, source.as_deref())),
                description: text(4)?,
                rows: rows
                    .into_iter()
                    .filter_map(|(label, value)| Some((label, value.filter(|v| !v.is_empty())?)))
                    .collect(),
                sources: string_list(&r.get::<_, String>(13)?),
                organised: Organised::default(),
            })
        },
    );
    let Some(mut details) = details.optional()? else {
        return Ok(None);
    };
    details.organised = organised::read(conn, id)?;
    Ok(Some(details))
}

/// MyMediaScanner writes every score as out of 10, but IGDB's are out of 100 (`igdb_mapper.dart`
/// stores them as they come), so it shows "94.5/10".
fn critic_label(score: f64, source: Option<&str>) -> String {
    let scale = if score > 10.0 { 100 } else { 10 };
    let label = format!(
        "{}/{scale} {}",
        one_decimal(score),
        source.unwrap_or_default()
    );
    label.trim_end().to_string()
}

/// The `extra_metadata` fields MyMediaScanner shows for each type (`MediaTypeMetadataFields`). A value
/// of another shape than it expects, which breaks its panel, is left out.
fn type_fields(media_type: MediaType, extra: &str) -> Vec<(&'static str, Option<String>)> {
    let extra: serde_json::Value = serde_json::from_str(extra).unwrap_or_default();
    let text = |key: &str| extra[key].as_str().map(String::from);
    let any = |key: &str| match &extra[key] {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        value => Some(value.to_string()),
    };
    let list = |key: &str| {
        let values = extra[key].as_array()?.iter();
        let values = values.map(|v| v.as_str().map_or_else(|| v.to_string(), String::from));
        Some(values.collect::<Vec<_>>().join(", "))
    };
    match media_type {
        MediaType::Film | MediaType::Tv => vec![
            ("Director", text("director")),
            (
                "Runtime",
                any("runtime_minutes").map(|m| format!("{m} min")),
            ),
        ],
        MediaType::Music => vec![("Artist", list("artists")), ("Label", text("label"))],
        MediaType::Book => vec![
            ("Author", list("authors")),
            ("Pages", any("page_count")),
            ("ISBN", text("isbn13").or_else(|| text("isbn10"))),
        ],
        MediaType::Game | MediaType::Unknown => Vec::new(),
    }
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

/// Live items with this barcode, the wishlist included, by title. Compared here and not in SQL, so
/// that there is one rule for what is the same barcode.
pub fn with_barcode(conn: &Connection, barcode: &str) -> rusqlite::Result<Vec<BarcodeMatch>> {
    let mut items = conn.prepare(
        "SELECT barcode, title, media_type, year, ownership_status IS 'wishlist' FROM media_items
         WHERE deleted = 0",
    )?;
    let mut rows = items.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        if barcode::is_same(barcode, &row.get::<_, String>(0)?) {
            found.push(BarcodeMatch {
                title: row.get(1)?,
                media_type: row.get(2)?,
                year: row.get(3)?,
                wishlist: row.get(4)?,
            });
        }
    }
    found.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(found)
}

/// The live items, on the wishlist too, with this title (in upper or lower case) and this year.
/// MyMediaScanner means to do the same, but compares with SQLite's `lower()`, which only knows A to Z,
/// so it never finds a title with another capital in it.
pub fn with_title(
    conn: &Connection,
    title: &str,
    year: Option<i64>,
) -> rusqlite::Result<Vec<BarcodeMatch>> {
    let title = title.to_lowercase();
    let mut items = conn.prepare(
        "SELECT title, media_type, year, ownership_status IS 'wishlist' FROM media_items
         WHERE deleted = 0 AND year IS ?1",
    )?;
    let mut rows = items.query([year])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let item = BarcodeMatch {
            title: row.get(0)?,
            media_type: row.get(1)?,
            year: row.get(2)?,
            wishlist: row.get(3)?,
        };
        if item.title.to_lowercase() == title {
            found.push(item);
        }
    }
    found.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(found)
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
    let mut tags = tags::by_item(conn)?;
    conn.prepare(
        "SELECT id, title, subtitle, media_type, year, barcode, format, description, date_added,
                user_rating, genres, cover_url FROM media_items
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
        item.tags = tags.remove(&item.id).unwrap_or_default();
        item.cover_url = r
            .get::<_, Option<String>>(11)?
            .filter(|address| !address.is_empty());
        item.reindex();
        Ok(item)
    })?
    .collect()
}

/// The items without a cover.
#[derive(Debug, Default, PartialEq)]
pub struct Missing {
    pub items: Vec<Coverless>,
    /// How many others there are, of types that no service here knows.
    pub others: usize,
}

/// The items without a cover, the newest first, those on the wishlist included.
pub fn without_cover(conn: &Connection) -> rusqlite::Result<Missing> {
    let mut items = conn.prepare(
        "SELECT id, media_type, barcode, title, subtitle, extra_metadata FROM media_items
         WHERE deleted = 0 AND coalesce(cover_url, '') = '' ORDER BY date_added DESC, id DESC",
    )?;
    let mut rows = items.query([])?;
    let mut missing = Missing::default();
    while let Some(row) = rows.next()? {
        let media_type = MediaType::from_stored(&row.get::<_, String>(1)?);
        let (id, barcode, title): (String, String, String) =
            (row.get(0)?, row.get(2)?, row.get(3)?);
        let Some(mut item) = Coverless::new(&id, media_type, &barcode, &title) else {
            missing.others += 1;
            continue;
        };
        let creator: Option<String> = row.get(4)?;
        item.creator = creator.filter(|creator| !creator.trim().is_empty());
        let extra: serde_json::Value =
            serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default();
        let id = |key: &str| extra.get(key)?.as_str().map(Into::into);
        item.release = id("musicbrainz_release_id");
        item.release_group = id("musicbrainz_release_group_id");
        missing.items.push(item);
    }
    Ok(missing)
}

/// Gives an item the cover that was found for it. Returns false, and changes nothing, if it has one by
/// now or is no longer there.
pub fn set_missing_cover(
    conn: &mut Connection,
    id: &str,
    address: &str,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    logged_change(
        conn,
        "UPDATE media_items SET cover_url = ?1, updated_at = ?2
         WHERE id = ?3 AND deleted = 0 AND coalesce(cover_url, '') = ''",
        params![address, now_ms, id],
        Entity::MediaItem,
        id,
        Operation::Update,
        now_ms,
    )
}
