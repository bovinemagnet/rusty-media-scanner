# Flutter schema-26 populated snapshot

`snapshot.sqlite` is a MyMediaScanner database at schema version 26, written by MyMediaScanner's own repositories and DAOs, with synthetic data in all 19 tables. It is the test input for the Phase 1 importer (P1.4). The schema is identical to the empty-schema fixture in `../flutter-schema-26/`.

All data is synthetic. Names say "Fixture", e-mail addresses use `example.com`, and paths start with `/fixtures/`.

## Files

| File | Purpose |
| --- | --- |
| `snapshot.sqlite` | The database (262,144 bytes, 4,096-byte pages, rollback journal) |
| `manifest.json` | What the generator is meant to write: row counts, soft deletes, joins, exact values, JSON values, FTS matches and timestamp columns |
| `verify.py` | Checks the snapshot against the manifest with the Python standard library only, independently of Flutter |
| `generator/populate_snapshot_test.dart` | The generator, run as a `flutter test` in a scratch clone of MyMediaScanner |

## Verification

```sh
python3 tests/fixtures/flutter-schema-26-populated/verify.py
```

`verify.py` checks:
- **Database file:** no leftover `-wal`, `-shm` or `-journal` file; `user_version` 26; `integrity_check`; an empty `foreign_key_check`.
- **Schema:** identical to `../flutter-schema-26/schema.sql`.
- **Rows:** every table is non-empty, and every declared row count, soft delete, soft-deleted join row, media type and exact or JSON value matches.
- **`sync_log`:** a row exists for each repository-written entity listed in the manifest, and every payload is valid JSON.
- **FTS5:** `integrity-check` passes (run on an in-memory copy), and the Unicode `MATCH` queries return the expected items.
- **Timestamps:** every listed timestamp column holds milliseconds since the epoch.

CI runs it in the "Fixtures" job. Against the empty schema-26 database it reports 64 failures, so the checks are not vacuous.

## Provenance

- Source: MyMediaScanner, commit `10991ed209b0abf40804d31b7effdb494b87a44d`. Both projects have the same owner.
- Generated on 2026-12-18 in a scratch clone of that commit, never in the live repository. No user database was opened.
- `AppDatabase.forTesting(NativeDatabase(file))` runs the real `onCreate`, including FTS5.
- Production opens the database through `drift_flutter`'s `driftDatabase` with no `setup` callback, so it uses the same `NativeDatabase`. The app sets no journal mode, and this file uses SQLite's default rollback journal. This was not compared with a real install.

To regenerate (`SNAPSHOT_OUT` must be an absolute path):

```sh
cp generator/populate_snapshot_test.dart <clone>/test/zz_populate_snapshot_test.dart
cd <clone> && SNAPSHOT_OUT=/abs/path/snapshot.sqlite flutter test test/zz_populate_snapshot_test.dart
python3 verify.py /abs/path/snapshot.sqlite
```

A regenerated file is logically equivalent but not byte-identical: the repositories stamp `DateTime.now()` on updates and `sync_log` rows, and generate UUID v7 IDs for `sync_log` and series. The manifest therefore keys on the IDs the generator supplies, on series external IDs and on TMDB IDs.

## How each table was written

Most rows go through the repositories, so their values and `sync_log` payloads are exactly what the app writes. `manifest.json` (`dao_level_rows`) lists the rest:

- **`media_items` row `med-dvd-legacy`:** `media_type = 'dvd'` was written at DAO level, because Flutter's `MediaType` has no such value. Flutter's own tests store `'dvd'`, and `MediaType.fromString` reads it as `unknown`.
- **Playlists and playlist tracks:** written through `PlaylistDao`, with the same companions `PlaylistNotifier` builds.
- **Batch sessions and queue items:** written through `BatchSessionDao`, with queue items mapped by `batchItemToCompanion`.
- **`barcode_cache` and `sync_conflicts`:** written through their DAOs, with the companion shapes of `MetadataRepositoryImpl._cacheResponse` and `SyncRepositoryImpl._conflictToCompanion`.
- **`tmdb_account_sync_items`:** built by `TmdbAccountMapper.bucketCompanion` and written through `TmdbAccountSyncDao`.

What it contains:
- **Soft deletes:** one each in `media_items`, `tags`, `shelves`, `playlists` and `locations`.
- **Soft-deleted join rows:** one tag assignment and one shelf item.
- **Unicode:** CJK, accented Latin, emoji and an em dash.
- **Metadata:** an unknown nested key in `extra_metadata`.
- **Barcodes:** a UPC-A barcode with a leading zero.
- **Relationships:** a two-level location hierarchy; a returned loan and an open one.
- **Rip library:** a linked rip album with AccurateRip and quality fields and CUE-style start and end times, and an unlinked two-disc album.
- **Batches:** a completed batch and an active one.
- **Sync:** two field-level conflicts, and TMDB watchlist and favourite rows, one linked to a media item.

## Findings for the importer and sync

- **Timestamps:** every timestamp column listed in the manifest is in milliseconds since the epoch, including the ones the repositories stamp themselves. The empty-schema README left this open.
- **`sync_log` payloads:** they are snake_case row snapshots. `genres`, `extra_metadata` and `source_apis` hold JSON encoded as a string inside the JSON payload, for example `"genres":"[\"Animation\",\"Fantasy\"]"`. The Rust sync code must produce and accept the same nesting.
- **`sync_log` contents:** repository writes produced 35 rows with `entity_type` values `media_item`, `tag`, `media_item_tag`, `shelf`, `shelf_item`, `borrower`, `loan`, `location` and `series`, and operations `insert`, `update` and `delete`. Rip library, playlist, batch, barcode-cache and TMDB writes log nothing.
- **Booleans:** stored as `INTEGER` 0 or 1, including the TMDB `CHECK` columns.
