# Data model

Rust schema 1 is MyMediaScanner schema 27, table for table and column for column ([record 0004](decisions/0004-phase-1-storage.md) item 1). Schema 2 changes only the full-text update triggers (record 0004 item 18). This document records what the columns *hold*: the value sets, units and JSON shapes that MyMediaScanner writes. The DDL alone doesn't say. It is P1.2's "document exact enums, nullable values, JSON fields and units".

Sources: the schema in `tests/fixtures/flutter-schema-27/schema.sql`, the timestamp list in the schema-26 fixture's manifest, and a read of MyMediaScanner's Dart source at `b81523a` (repositories, DAOs, mappers, entities and use cases), checked by sampling against the source. Where a value set comes from code, not a constraint, the database will accept anything. Rust must read unknown values the way MyMediaScanner does and must keep the stored text unchanged.

`tests/schema.rs` (`the_data_model_document_covers_every_column`) fails if a column in the schema has no row here.

## Conventions

- **Times** are Unix time in milliseconds, as INTEGER. No column holds seconds or text dates.
- **Booleans** are INTEGER 0/1. Some have a CHECK constraint; `deleted`, `consumed` and `synced` don't.
- **IDs** are TEXT, usually UUID v7. Exceptions are noted per table. Join tables have composite keys.
- **References** between tables are not enforced: foreign keys are off, as in MyMediaScanner (record 0004 item 3). An import reports dangling references as warnings.
- **Enums** are stored as the Dart enum's `name` (camelCase, case-sensitive), except where noted. Readers map unknown values to a fallback (named per column). Sync pull writes remote values without checking them, except `ownership_status`, so any text can appear.
- **JSON in TEXT** is noted per column. Readers tolerate malformed values (named per column).
- **Money** (`price_paid`, `current_value`) has no currency column.

### `barcode_cache`

Primary key: `barcode`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `barcode` | TEXT | no |  | Upper-cased with whitespace and dashes removed (for example `TT0133093`, `GNUDB:ABCD1234`) |
| `media_type_hint` | TEXT | yes |  | `film`, `tv`, `music`, `book`, `game` or null (UPCitemdb) |
| `response_json` | TEXT | no |  | The provider response as JSON. GnuDB: `{"candidates":[{disc_id, category, artist, album_title, year, genre, track_titles[], extended_album}]}` |
| `source_api` | TEXT | no |  | Same set as `media_items.source_apis`; an unknown value is a cache miss |
| `cached_at` | INTEGER | no |  | Unix time in **milliseconds**; entries expire after 7 days |

### `batch_queue_items`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `session_id` | TEXT | no |  |  |
| `barcode` | TEXT | no |  |  |
| `barcode_type` | TEXT | no |  | Free text, not an enum. Scans store `BarcodeType.name` (`ean13`, `upcA`, `isbn13`, `isbn10`, `imdbId`, `unknown`); other writers store `MANUAL`, `TMDB`, `IMPORT`, `cddb` or `''`. Read back unchanged |
| `status` | TEXT | no |  | `confirmed`, `conflict`, `notFound`, `duplicate`, `saved` (`BatchItemStatus.name`); unknown reads as `notFound` |
| `scanned_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `metadata_json` | TEXT | yes |  | camelCase object: `barcode`, `barcodeType`, `mediaType`, `title`, `subtitle`, `description`, `coverUrl`, `year`, `publisher`, `format`, `genres[]`, `extraMetadata{}`, `sourceApis[]`, `criticScore`, `criticSource`; Rusty Media Scanner adds `seriesExternalId` and `seriesName` at the end if there is a series, which MyMediaScanner passes over |
| `scan_result_json` | TEXT | yes |  | One of `{"type":"single","metadata":{…},"isDuplicate":bool}`, `{"type":"multiMatch","barcode","barcodeType","candidates":[{sourceApi, sourceId, title, subtitle, coverUrl, year, format, mediaType}]}`, `{"type":"notFound","barcode","barcodeType"}`; an unknown `type` reads as notFound. Rusty Media Scanner adds `country`, `label` and `catalogueNumber` at the end of a candidate that has them |
| `sort_order` | INTEGER | no | `0` |  |

### `batch_sessions`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `created_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `completed_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `status` | TEXT | no | `'active'` | `active` (default), `completed`, `discarded`; plain strings, no enum |
| `item_count` | INTEGER | no | `0` | Number of queue items |

### `borrowers`

Primary key: `id`. Logged to `sync_log` as `borrower`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `name` | TEXT | no |  |  |
| `email` | TEXT | yes |  |  |
| `phone` | TEXT | yes |  |  |
| `notes` | TEXT | yes |  |  |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `loans`

Primary key: `id`. Logged to `sync_log` as `loan`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `media_item_id` | TEXT | no |  | References `media_items.id` |
| `borrower_id` | TEXT | no |  | References `borrowers.id` |
| `lent_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `returned_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `due_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `notes` | TEXT | yes |  |  |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `locations`

Primary key: `id`. Logged to `sync_log` as `location`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `parent_id` | TEXT | yes |  | The location that this one is in, or null at the top level. It may be deleted: MyMediaScanner leaves what is in a deleted location as it was. This app moves it up |
| `name` | TEXT | no |  | Not unique |
| `sort_order` | INTEGER | no | `0` | Order among the locations beside it, then by name. Neither app has a control for it |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `media_item_tags`

Primary key: `media_item_id`, `tag_id`. Logged to `sync_log` as `media_item_tag`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `media_item_id` | TEXT | no |  | References `media_items.id` |
| `tag_id` | TEXT | no |  | References `tags.id` |
| `updated_at` | INTEGER | no | `0` | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `media_items`

Primary key: `id`. Logged to `sync_log` as `media_item`. Soft-deleted rows stay (`deleted = 1`); the FTS triggers index only `deleted = 0`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  | UUID v7 text; TMDB account conversion uses `mi-<microseconds>` |
| `barcode` | TEXT | no |  | As scanned. Synthetic forms: `MANUAL-<uuid v7>`, `tmdb:<id>`, `import:<source>:<row>`, `gnudb:<disc id>`, `''` |
| `barcode_type` | TEXT | no |  | Free text, not an enum. Scans store `BarcodeType.name` (`ean13`, `upcA`, `isbn13`, `isbn10`, `imdbId`, `unknown`); other writers store `MANUAL`, `TMDB`, `IMPORT`, `cddb` or `''`. Read back unchanged |
| `media_type` | TEXT | no |  | `film`, `tv`, `music`, `book`, `game`, `unknown`. Read with `MediaType.fromString`, which lowercases and maps anything else (such as the legacy `dvd`) to `unknown`; the stored text is kept as it is. Sync pull writes `''` when absent |
| `title` | TEXT | no |  |  |
| `subtitle` | TEXT | yes |  |  |
| `description` | TEXT | yes |  |  |
| `cover_url` | TEXT | yes |  |  |
| `year` | INTEGER | yes |  | Calendar year |
| `publisher` | TEXT | yes |  |  |
| `format` | TEXT | yes |  |  |
| `genres` | TEXT | no | `'[]'` | JSON array of strings, `[]` by default. Non-string elements are dropped on read; a non-array reads as `[]`. Invalid JSON also reads as `[]` here, where MyMediaScanner's decode would throw |
| `extra_metadata` | TEXT | no | `'{}'` | Flat JSON object, `{}` by default; a non-object reads as `{}`. Keys vary by source: TMDB `tmdb_id` (int), `media_type` (`movie`&#124;`tv`); TVDB `tvdb_id`, `tvdb_slug`, `network`, `country`; books `authors` (list), `isbn10`, `isbn13`, `page_count`, `google_books_id`, `open_library_key`; music `artists` (list), `label`, `catalogue_number`, `discogs_release_id`, `musicbrainz_*` ids, `release_date`, `release_country`, `packaging`, `status`, `track_count`, `disc_count`, `track_listing` (list of `{position, title, duration or duration_ms}`); IGDB `igdb_id`, `developer`; GnuDB `gnudb_disc_id`, `gnudb_category`, `gnudb_track_titles`, `gnudb_album_notes`; TheAudioDB `theaudiodb_*`; form `resolution`. The list may be incomplete |
| `source_apis` | TEXT | no | `'[]'` | JSON array of strings: `tmdb`, `tvdb`, `discogs`, `musicbrainz`, `google_books`, `open_library`, `upcitemdb`, `igdb`, `gnudb` |
| `user_rating` | REAL | yes |  | 0–5 scale; TMDB conversion stores the TMDB rating ÷ 2 |
| `user_review` | TEXT | yes |  |  |
| `critic_score` | REAL | yes |  | 0–10 for TMDB; Discogs and Google Books are doubled into 0–10; IGDB stores its raw rating (believed 0–100, unverified) |
| `critic_source` | TEXT | yes |  | `TMDB`, `Discogs`, `IGDB`, `Google Books`, `TheAudioDB` (display names, not an enum) |
| `date_added` | INTEGER | no |  | Unix time in **milliseconds** |
| `date_scanned` | INTEGER | no |  | Unix time in **milliseconds** |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `synced_at` | INTEGER | yes |  | Unix time in **milliseconds** (set when a sync merges the row); not in the `sync_log` payload (record 0004 item 5) |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 (soft delete) |
| `ownership_status` | TEXT | no | `'owned'` | `owned`, `wishlist`. Unknown values read as `owned`; sync pull coerces them to `owned` |
| `condition` | TEXT | yes |  | `mint`, `nearMint`, `good`, `fair`, `poor`. Unknown values read as null |
| `price_paid` | REAL | yes |  | Amount with no currency stored |
| `acquired_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `retailer` | TEXT | yes |  |  |
| `current_value` | REAL | yes |  | Amount with no currency stored |
| `current_value_as_of` | INTEGER | yes |  | Unix time in **milliseconds** |
| `location_id` | TEXT | yes |  |  |
| `series_id` | TEXT | yes |  |  |
| `series_position` | INTEGER | yes |  | Position within the series |
| `progress_current` | INTEGER | yes |  | Counted in `progress_unit` |
| `progress_total` | INTEGER | yes |  | Counted in `progress_unit` |
| `progress_unit` | TEXT | yes |  | `page`, `chapter`, `episode`, `minute`. Unknown values read as null. Default on starting: `page` (book), `episode` (TV), `minute` (otherwise) |
| `started_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `completed_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `consumed` | INTEGER | no | `0` | Boolean 0/1 |

### `playlist_tracks`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `playlist_id` | TEXT | no |  | References `playlists.id` |
| `rip_track_id` | TEXT | no |  | References `rip_tracks.id` |
| `sort_order` | INTEGER | no |  |  |
| `added_at` | INTEGER | no |  | Unix time in **milliseconds** |

### `playlists`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `name` | TEXT | no |  |  |
| `description` | TEXT | yes |  |  |
| `cover_album_id` | TEXT | yes |  | References `rip_albums.id` by convention (no constraint) |
| `created_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `rip_albums`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `library_path` | TEXT | no |  | The album folder: relative to the rip library root when it is inside it, otherwise the absolute path as scanned. The root is a MyMediaScanner preference, not in the database. The fixture's generator stored absolute paths |
| `artist` | TEXT | yes |  |  |
| `album_title` | TEXT | yes |  |  |
| `barcode` | TEXT | yes |  |  |
| `track_count` | INTEGER | no |  |  |
| `disc_count` | INTEGER | no | `1` |  |
| `total_size_bytes` | INTEGER | no |  | Bytes |
| `media_item_id` | TEXT | yes |  | References `media_items.id` |
| `last_scanned_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `cue_file_path` | TEXT | yes |  | Like `library_path`: relative to the rip library root when inside it, otherwise absolute |
| `gnudb_disc_id` | TEXT | yes |  | 8 lower-case hex digits, set by the GnuDB lookup. **Flutter bug:** a rescan resets it to null (see below; MyMediaScanner issue #173) |
| `cover_path` | TEXT | yes |  | Absolute path into MyMediaScanner's own cover cache (`<application support>/rip_covers/<hash>.jpg`, `RipCoverExtractor`). A cache rebuilt by a rescan, not user media |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `rip_tracks`

Primary key: `id`. Not logged to `sync_log`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `rip_album_id` | TEXT | no |  | References `rip_albums.id` |
| `disc_number` | INTEGER | no | `1` |  |
| `track_number` | INTEGER | no |  |  |
| `title` | TEXT | yes |  |  |
| `file_path` | TEXT | no |  | Absolute path of the audio file (`file.path`). CUE tracks share their sheet's audio file |
| `duration_ms` | INTEGER | yes |  | Milliseconds. CUE tracks: `end_ms - start_ms` |
| `file_size_bytes` | INTEGER | no |  | Bytes; 0 for CUE tracks |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `start_ms` | INTEGER | yes |  | Milliseconds into the file (CUE); null means the start of the file |
| `end_ms` | INTEGER | yes |  | Milliseconds into the file (CUE); null means the end of the file |
| `accuraterip_status` | TEXT | yes |  | `verified`, `mismatch`, `not_found`, `not_checked`, or null (not analysed). Readers test only `verified` and `mismatch` |
| `accuraterip_confidence` | INTEGER | yes |  | Number of matching AccurateRip submissions |
| `accuraterip_crc_v1` | TEXT | yes |  | 8 upper-case hex digits, zero-padded (computed; from a log only when verified) |
| `accuraterip_crc_v2` | TEXT | yes |  | 8 upper-case hex digits, zero-padded (computed; from a log only when verified) |
| `peak_level` | REAL | yes |  | Fraction 0.0–1.0, from the rip log (percent ÷ 100) |
| `track_quality` | REAL | yes |  | Fraction 0.0–1.0, from the rip log |
| `copy_crc` | TEXT | yes |  | CRC-32 hex from the rip log |
| `click_count` | INTEGER | yes |  | Defects found; 0, not null, once the detector has run |
| `pop_count` | INTEGER | yes |  | Defects found; 0, not null, once the detector has run |
| `clipping_count` | INTEGER | yes |  | Defects found; 0, not null, once the detector has run |
| `dropout_count` | INTEGER | yes |  | Defects found; 0, not null, once the detector has run |
| `defect_confidence` | REAL | yes |  | 0.0–1.0 |
| `rip_log_source` | TEXT | yes |  | `EAC`, `XLD`, `CUERIPPER`, `WHIPPER`, `DBPOWERAMP`, `UNKNOWN` (upper-cased `RipLogFormat.name`), or null |
| `quality_checked_at` | INTEGER | yes |  | Unix time in **milliseconds** |

### `series`

Primary key: `id`. Logged to `sync_log` as `series`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `external_id` | TEXT | no |  | `tmdb:<collection id>` or `mb:<release group id>` |
| `name` | TEXT | no |  |  |
| `media_type` | TEXT | no |  | `film`, `tv`, `music`, `book`, `game`, `unknown`. Read with `MediaType.fromString`, which lowercases and maps anything else (such as the legacy `dvd`) to `unknown`; the stored text is kept as it is. Sync pull writes `''` when absent |
| `source` | TEXT | no |  | The `external_id` prefix: `tmdb`, `mb` or `unknown` (the Dart entity comment says `musicbrainz`/`google_books`, which nothing writes) |
| `total_count` | INTEGER | yes |  |  |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `shelf_items`

Primary key: `shelf_id`, `media_item_id`. Logged to `sync_log` as `shelf_item`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `shelf_id` | TEXT | no |  | References `shelves.id` |
| `media_item_id` | TEXT | no |  | References `media_items.id` |
| `position` | INTEGER | no | `0` | Order on the shelf, which may have gaps and repeats; items at one position are shown by their IDs. Moving an item numbers the whole shelf 0, 1, 2…. A `sync_log` delete payload that MyMediaScanner wrote before `a725195` says 0 (its issue #174); this app logs the row's position (record 0007, slice 3) |
| `updated_at` | INTEGER | no | `0` | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `shelves`

Primary key: `id`. Logged to `sync_log` as `shelf`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `name` | TEXT | no |  |  |
| `description` | TEXT | yes |  |  |
| `sort_order` | INTEGER | no | `0` |  |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `sync_conflicts`

Primary key: `entity_type`, `entity_id`, `field_name`. Not logged to `sync_log`. Primary key is the triple; there is no resolution column (resolutions are only in `sync_log`).

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `entity_type` | TEXT | no |  | Always `media_item` |
| `entity_id` | TEXT | no |  |  |
| `field_name` | TEXT | no |  | A snake_case `media_items` column other than `id`, the timestamps and `deleted` |
| `local_value_json` | TEXT | no |  | `jsonEncode(value)`; `genres`, `extra_metadata`, `source_apis` end up double-encoded |
| `remote_value_json` | TEXT | no |  | `jsonEncode(value)` |
| `local_updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `remote_updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `detected_at` | INTEGER | no |  | Unix time in **milliseconds** |

### `sync_log`

Primary key: `id`. Not logged to `sync_log`. Written in the same transaction as every local change (record 0004 item 5).

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  | UUID v7 text |
| `entity_type` | TEXT | no |  | `media_item`, `shelf`, `shelf_item`, `tag`, `media_item_tag`, `borrower`, `loan`, `location`, `series` |
| `entity_id` | TEXT | no |  | Row id; joins use `shelfId&#124;mediaItemId` and `mediaItemId&#124;tagId`. Conflict resolutions use `<entity id>_<field>_<ms>` |
| `operation` | TEXT | no |  | `insert`, `update`, `delete`, `conflict_resolution` (written already synced, never pushed). Push upserts the payload whatever the operation |
| `payload_json` | TEXT | no |  | Flat snake_case row in MyMediaScanner's key order; `genres`, `extra_metadata`, `source_apis` nested as strings. Conflict resolutions: `{"fieldName", "resolution": "keepLocal"&#124;"keepRemote"&#124;"keepBoth"}` |
| `created_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `attempted_at` | INTEGER | yes |  | Unix time in **milliseconds** (last push attempt) |
| `synced` | INTEGER | no | `0` | Boolean 0/1 |
| `error_message` | TEXT | yes |  |  |
| `duration_ms` | INTEGER | yes |  | Push round trip in milliseconds |
| `direction` | TEXT | yes |  | `push`, `pull` or null |
| `resolved_by` | TEXT | yes |  | `auto` (pushed), `user` (conflict resolved), `remote` (superseded by a pull) or null; the Dart table comment lists only the first two |

### `tags`

Primary key: `id`. Logged to `sync_log` as `tag`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  |  |
| `name` | TEXT | no |  |  |
| `colour` | TEXT | yes |  | `#RRGGBB` expected on read; the UI never sets it |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `deleted` | INTEGER | no | `0` | Boolean 0/1 |

### `tmdb_account_sync_items`

Primary key: `id`. Not logged to `sync_log`. The TMDB "bucket" (watchlist, rated, favourite, saved) is derived from `watchlist`, `favorite` and `tmdb_rating`; it isn't stored.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `id` | TEXT | no |  | `tmb-<hex8>-<hex4>-<hex4>-<ms hex>`, not a UUID |
| `media_item_id` | TEXT | yes |  |  |
| `tmdb_id` | INTEGER | no |  |  |
| `tmdb_media_type` | TEXT | no |  | `movie` or `tv` |
| `barcode` | TEXT | yes |  |  |
| `title_snapshot` | TEXT | yes |  |  |
| `poster_path_snapshot` | TEXT | yes |  |  |
| `tmdb_rating` | REAL | yes |  | TMDB scale 0.5–10 |
| `local_rating_snapshot` | REAL | yes |  | Last pushed rating, TMDB scale |
| `watchlist` | INTEGER | no | `0` | Boolean 0/1 (CHECK) |
| `favorite` | INTEGER | no | `0` | Boolean 0/1 (CHECK) |
| `list_ids_json` | TEXT | no | `'[]'` | JSON array of integers; nothing writes it except the default `[]` |
| `account_state_json` | TEXT | no | `'{}'` | `{"id": int, "favorite": bool, "watchlist": bool, "rated": false &#124; {"value": number} &#124; null}` |
| `local_dirty` | INTEGER | no | `0` | Boolean 0/1 (CHECK) |
| `remote_dirty` | INTEGER | no | `0` | Boolean 0/1 (CHECK) |
| `last_pulled_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `last_pushed_at` | INTEGER | yes |  | Unix time in **milliseconds** |
| `last_error` | TEXT | yes |  | Free text. The DAO filters on `conflict:user-resolution-required`, which nothing writes |
| `created_at` | INTEGER | no |  | Unix time in **milliseconds** |
| `updated_at` | INTEGER | no |  | Unix time in **milliseconds** |

## Rust only

### `schema_migrations`

Primary key: `version`. Not logged to `sync_log`. The Rust migration ledger (record 0004 item 2); MyMediaScanner has no such table, and the importer never copies one in. `PRAGMA user_version` mirrors the highest `version`.

| Column | Type | Null | Default | Meaning and encoding |
| --- | --- | --- | --- | --- |
| `version` | INTEGER | no |  | Migration number; 1 is MyMediaScanner schema 27 |
| `name` | TEXT | no |  | Description, such as `initial: MyMediaScanner schema 27 tables` |
| `applied_at` | INTEGER | no |  | Unix time in **milliseconds** |

## Findings in MyMediaScanner

These came out of the read. They are recorded here, not copied as features, and none blocks the port.

- **`rip_albums.gnudb_disc_id` is cleared by a rescan (a bug, MyMediaScanner issue #173).** On rescan, `scan_rip_library_usecase.dart` rebuilds the `RipAlbum` without `gnudbDiscId`. Then `_albumCompanion` writes `Value(null)` through `rip_library_dao.dart` `updateAlbumAndReplaceTracks`. The only writer that sets the ID again is the GnuDB lookup the user starts from the album dialog (`lookup_gnudb_for_rip_usecase.dart`), which recalculates it from the CUE sheet. Until then the quality report shows no disc ID. Rust should keep the disc ID when it ports the rescan.
- **Comments and code disagree:**
  - `series.source` is documented as `musicbrainz`/`google_books`, but the code writes `mb`.
  - `sync_log.resolved_by` is documented as `auto`/`user`, but `remote` is written too.
  - The DAO filters `tmdb_account_sync_items.last_error` on a marker that nothing writes, and nothing writes `list_ids_json`.
- **Not every ID is a UUID.** TMDB conversion makes media-item IDs of the form `mi-<microseconds>`, and TMDB account rows use `tmb-…`. Rust must treat IDs as opaque text.
