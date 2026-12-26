//! The batch that is waiting to be saved, in MyMediaScanner's rows (`BatchSessionDao`) and its JSON
//! (`batch_item_mapper.dart`). Batches are never synced.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use scanner_domain::barcode;
use scanner_domain::batch::{Item, Status};
use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{Answer, Candidate, Found, Source};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// `_metadataResultToMap`: its keys in its order, and after them the series, which it has no keys for.
/// It passes over keys that it doesn't know.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Metadata {
    barcode: Option<String>,
    barcode_type: Option<String>,
    media_type: Option<String>,
    title: Option<String>,
    subtitle: Option<String>,
    description: Option<String>,
    cover_url: Option<String>,
    year: Option<i64>,
    publisher: Option<String>,
    format: Option<String>,
    genres: Option<Vec<String>>,
    extra_metadata: Option<Box<RawValue>>,
    source_apis: Option<Vec<String>>,
    critic_score: Option<f64>,
    critic_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_external_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_name: Option<String>,
}

impl Metadata {
    fn new(item: &Item, found: &Found) -> Self {
        let found = found.clone();
        Self {
            barcode: Some(item.barcode.clone()),
            barcode_type: Some(item.barcode_type.clone()),
            media_type: Some(found.media_type.name().into()),
            title: found.title,
            subtitle: found.subtitle,
            description: found.description,
            cover_url: found.cover_url,
            year: found.year,
            publisher: found.publisher,
            format: found.format,
            genres: Some(found.genres),
            extra_metadata: RawValue::from_string(found.extra_metadata).ok(),
            source_apis: Some(found.sources),
            critic_score: found.critic_score,
            critic_source: found.critic_source,
            series_external_id: found.series_id,
            series_name: found.series_name,
        }
    }

    fn found(self) -> Found {
        let extra = self.extra_metadata.map(|extra| extra.get().to_string());
        Found {
            sources: self.source_apis.unwrap_or_default(),
            media_type: MediaType::from_stored(&self.media_type.unwrap_or_default()),
            title: self.title,
            subtitle: self.subtitle,
            description: self.description,
            year: self.year,
            publisher: self.publisher,
            format: self.format,
            genres: self.genres.unwrap_or_default(),
            cover_url: self.cover_url,
            series_id: self.series_external_id,
            series_name: self.series_name,
            critic_score: self.critic_score,
            critic_source: self.critic_source,
            extra_metadata: extra
                .filter(|extra| extra.starts_with('{'))
                .unwrap_or("{}".into()),
        }
    }
}

/// `_scanResultToMap`.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ScanResult {
    Single {
        metadata: Box<Metadata>,
        is_duplicate: bool,
    },
    MultiMatch {
        barcode: String,
        barcode_type: String,
        candidates: Vec<Offered>,
    },
    NotFound {
        barcode: String,
        barcode_type: String,
    },
}

/// `_candidateToMap`, and after its keys what else tells one release from another.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Offered {
    source_api: String,
    source_id: String,
    title: String,
    subtitle: Option<String>,
    cover_url: Option<String>,
    year: Option<i64>,
    format: Option<String>,
    media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalogue_number: Option<String>,
}

fn json(value: &impl Serialize) -> Option<String> {
    Some(serde_json::to_string(value).expect("these are always JSON"))
}

/// A barcode that was just scanned: nobody has answered yet. `is_there` says that the library or the
/// batch has it.
pub fn scanned(barcode: &str, is_there: bool, now_ms: i64) -> Item {
    let barcode = barcode::canonicalise(barcode);
    let barcode_type = barcode::detect(&barcode).name().to_string();
    Item {
        id: uuid::Uuid::now_v7().to_string(),
        scanned_at: now_ms,
        status: if is_there {
            Status::Duplicate
        } else {
            Status::NotFound
        },
        metadata: None,
        result: json(&ScanResult::NotFound {
            barcode: barcode.clone(),
            barcode_type: barcode_type.clone(),
        }),
        barcode,
        barcode_type,
    }
}

/// The item with what a service answered about it.
pub fn answered(item: &Item, source: Source, answer: &Answer) -> Item {
    let (metadata, result) = match answer {
        Answer::Nothing => (
            None,
            ScanResult::NotFound {
                barcode: item.barcode.clone(),
                barcode_type: item.barcode_type.clone(),
            },
        ),
        Answer::One(found) => (
            json(&Metadata::new(item, found)),
            ScanResult::Single {
                metadata: Box::new(Metadata::new(item, found)),
                is_duplicate: false,
            },
        ),
        Answer::Several(candidates) => {
            let offer = |candidate: &Candidate| {
                let candidate = candidate.clone();
                Offered {
                    source_api: source.name().into(),
                    source_id: candidate.source_id,
                    title: candidate.title,
                    subtitle: candidate.subtitle,
                    cover_url: None,
                    year: candidate.year,
                    format: candidate.format,
                    media_type: Some(source.media_type().name().into()),
                    country: candidate.country,
                    label: candidate.label,
                    catalogue_number: candidate.catalogue_number,
                }
            };
            let result = ScanResult::MultiMatch {
                barcode: item.barcode.clone(),
                barcode_type: item.barcode_type.clone(),
                candidates: candidates.iter().map(offer).collect(),
            };
            (None, result)
        }
    };
    Item {
        status: Status::of(answer),
        metadata,
        result: json(&result),
        ..item.clone()
    }
}

/// The item with the details that the user chose for it. What was offered is kept, as in MyMediaScanner.
pub fn chosen(item: &Item, found: &Found) -> Item {
    Item {
        status: Status::Confirmed,
        metadata: json(&Metadata::new(item, found)),
        ..item.clone()
    }
}

/// A duplicate that the user wants all the same: it goes on from what is known of it. MyMediaScanner
/// confirms it even if nothing is known, and then never saves it.
pub fn kept(item: &Item) -> Item {
    let status = if found(item).is_some() {
        Status::Confirmed
    } else if offered(item).is_some() {
        Status::Conflict
    } else {
        Status::NotFound
    };
    Item {
        status,
        ..item.clone()
    }
}

/// What will be saved, or `None` if there is nothing or it can't be read.
pub fn found(item: &Item) -> Option<Found> {
    let metadata: Metadata = serde_json::from_str(item.metadata.as_ref()?).ok()?;
    Some(metadata.found())
}

/// What there is to choose from, and the service it is from, as MyMediaScanner names it.
pub fn offered(item: &Item) -> Option<(String, Vec<Candidate>)> {
    let ScanResult::MultiMatch { candidates, .. } =
        serde_json::from_str(item.result.as_ref()?).ok()?
    else {
        return None;
    };
    let source = candidates.first()?.source_api.clone();
    let candidate = |offered: Offered| Candidate {
        source_id: offered.source_id,
        title: offered.title,
        subtitle: offered.subtitle,
        year: offered.year,
        format: offered.format,
        country: offered.country,
        label: offered.label,
        catalogue_number: offered.catalogue_number,
        ..Default::default()
    };
    Some((source, candidates.into_iter().map(candidate).collect()))
}

/// The batch that isn't finished. An import can bring several; one with something in it goes first.
fn session(conn: &Connection) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM batch_sessions AS session WHERE status = 'active'
         ORDER BY EXISTS (SELECT 1 FROM batch_queue_items WHERE session_id = session.id) DESC,
             created_at DESC, id
         LIMIT 1",
        [],
        |row| row.get(0),
    )
    .optional()
}

/// Its items, each with the number that orders it.
fn rows(conn: &Connection, session: &str) -> rusqlite::Result<Vec<(Item, i64)>> {
    conn.prepare(
        "SELECT id, barcode, barcode_type, scanned_at, status, metadata_json, scan_result_json,
             sort_order
         FROM batch_queue_items WHERE session_id = ?1 ORDER BY sort_order, scanned_at, id",
    )?
    .query_map([session], |row| {
        let mut item = Item {
            id: row.get(0)?,
            barcode: row.get(1)?,
            barcode_type: row.get(2)?,
            scanned_at: row.get(3)?,
            status: Status::from_stored(&row.get::<_, String>(4)?),
            metadata: row.get(5)?,
            result: row.get(6)?,
        };
        // MyMediaScanner leaves such an item confirmed, and never saves it.
        if item.status == Status::Confirmed && found(&item).is_none() {
            item.status = Status::NotFound;
        }
        Ok((item, row.get(7)?))
    })?
    .collect()
}

/// The batch as it was left, in its order.
pub fn waiting(conn: &Connection) -> rusqlite::Result<Vec<Item>> {
    let rows = match session(conn)? {
        Some(session) => rows(conn, &session)?,
        None => Vec::new(),
    };
    Ok(rows.into_iter().map(|(item, _)| item).collect())
}

/// Makes the stored batch hold these items in this order, all or nothing. A batch begins with its first
/// item. A row is written only where the item differs from what is read of it, so that nothing is lost of
/// a row this app doesn't understand.
pub fn store(conn: &mut Connection, items: &[Item], now_ms: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let session = match session(&tx)? {
        Some(session) => session,
        None if items.is_empty() => return Ok(()),
        None => {
            let id = uuid::Uuid::now_v7().to_string();
            tx.execute(
                "INSERT INTO batch_sessions (id, created_at) VALUES (?1, ?2)",
                params![id, now_ms],
            )?;
            id
        }
    };
    let stored = rows(&tx, &session)?.into_iter();
    let mut stored: HashMap<_, _> = stored.map(|row| (row.0.id.clone(), row)).collect();
    for (item, place) in items.iter().zip(0_i64..) {
        let Some((before, was_at)) = stored.remove(&item.id) else {
            tx.execute(
                "INSERT INTO batch_queue_items (id, session_id, barcode, barcode_type, status,
                     scanned_at, metadata_json, scan_result_json, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    item.id,
                    session,
                    item.barcode,
                    item.barcode_type,
                    item.status.name(),
                    item.scanned_at,
                    item.metadata,
                    item.result,
                    place
                ],
            )?;
            continue;
        };
        if before != *item {
            tx.execute(
                "UPDATE batch_queue_items SET status = ?2, metadata_json = ?3, scan_result_json = ?4
                 WHERE id = ?1",
                params![item.id, item.status.name(), item.metadata, item.result],
            )?;
        }
        if was_at != place {
            tx.execute(
                "UPDATE batch_queue_items SET sort_order = ?2 WHERE id = ?1",
                params![item.id, place],
            )?;
        }
    }
    for id in stored.keys() {
        tx.execute("DELETE FROM batch_queue_items WHERE id = ?1", [id])?;
    }
    tx.execute(
        "UPDATE batch_sessions SET item_count = ?2 WHERE id = ?1",
        params![session, items.len() as i64],
    )?;
    tx.commit()
}
