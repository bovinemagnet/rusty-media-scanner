# Flutter schema-27 fixture

`schema.sql` is the exact SQLite schema that MyMediaScanner's Drift `AppDatabase.onCreate` creates at schema version 27. It contains no rows. The Phase 1 importer (P1.4) must accept schema 26 (`../flutter-schema-26/`) and schema 27.

## What changed from schema 26

Schema 27 (MyMediaScanner commit `a33e8e0`) adds three indexes in `_createScalingIndexes`, both on create and on upgrade from 26:

| Index | Table and columns |
| --- | --- |
| `idx_media_items_status` | `media_items (ownership_status, deleted, date_added)` |
| `idx_rip_albums_media_item` | `rip_albums (media_item_id)` |
| `idx_rip_tracks_album` | `rip_tracks (rip_album_id, disc_number, track_number)` |

No table, column, trigger or FTS definition changed. The file has 37 statements: schema 26's 34 plus these 3.

## Provenance

- Source: MyMediaScanner `main` at commit `456c25d7109b6e942a7149f61df3af2cb9e23705`. Both projects have the same owner.
- Generated on 2026-12-18 in a scratch clone of that commit, not the live repository. No user database was opened.
- Generator: the same method as the schema-26 fixture. A temporary `flutter test` opened `AppDatabase.forTesting(NativeDatabase(file))`, which runs the real `onCreate`, and the SQL was exported in creation order without FTS5's internal tables:

```sh
sqlite3 schema-27-empty.sqlite "SELECT sql || ';' FROM sqlite_master
  WHERE sql IS NOT NULL AND NOT (type='table' AND name GLOB 'media_items_fts_*')
  ORDER BY rowid;" > schema.sql
```

- Drift sets `PRAGMA user_version = 27`. This file doesn't, so set it when building a database from it.

## Verification

```sh
python3 tests/fixtures/flutter-schema-27/verify.py
```

`verify.py` uses only the Python standard library. It builds the schema-26 and schema-27 fixtures in memory and checks that schema 27 is schema 26 plus exactly the three indexes above, with their SQL as stored by SQLite (which drops Flutter's `IF NOT EXISTS`). CI runs it in the "Fixtures" job.

Also checked on 2026-12-18, but not repeated in CI:
- **Rebuild:** `schema.sql`, rebuilt with `user_version` 27, gives the same SHA-256 over `PRAGMA user_version` plus `type, name, tbl_name, sql` from `sqlite_master` as the Drift-created database.
- **Upgrade from 26:** a copy of `../flutter-schema-26-populated/snapshot.sqlite`, opened with the schema-27 code, migrated to a schema with the same hash as the fresh schema-27 database. `integrity_check` passed, and every table's data was unchanged.
