# Flutter schema-26 fixture

`schema.sql` is the exact SQLite schema that MyMediaScanner's Drift `AppDatabase.onCreate` creates at schema version 26. It is the ground truth for the Phase 1 importer (P1.4) and for the populated fixture planned in P0.5. It contains no rows.

## Provenance

- Source: MyMediaScanner, commit `10991ed209b0abf40804d31b7effdb494b87a44d`. Both projects have the same owner.
- It was generated on 2026-12-17 in a scratch clone of that commit, not the live repository. No user database was opened.
- Generator: a temporary `flutter test` file in the clone (below) opened `AppDatabase.forTesting(NativeDatabase(file))`, which runs the real `onCreate`, including the custom FTS5 statements that a `drift_dev schema dump` would miss.

```dart
final db = AppDatabase.forTesting(NativeDatabase(File(outputPath)));
await db.customSelect('SELECT 1').get(); // opening runs onCreate
await db.close();
```

- The SQL was then exported in creation order. FTS5's internal tables (`media_items_fts_data`, `_idx`, `_docsize`, `_config`) are left out because SQLite creates them along with the virtual table:

```sh
sqlite3 schema-26-empty.sqlite "SELECT sql || ';' FROM sqlite_master
  WHERE sql IS NOT NULL AND NOT (type='table' AND name GLOB 'media_items_fts_*')
  ORDER BY rowid;" > schema.sql
```

## Contents

- 19 application tables, matching the database inventory in `docs/SOURCE_AUDIT.md` §3.
- The FTS5 table `media_items_fts`: an external-content index on `media_items` (title, subtitle, description, publisher, genres), maintained by 4 triggers.
- 10 explicit indexes. SQLite also creates automatic indexes for primary keys and `UNIQUE` constraints.
- Drift sets `PRAGMA user_version = 26`. This file doesn't, so set it when building a database from it.

## Verification

The SQL rebuilds a schema identical to the Drift-created database. Both produce the same SHA-256 over `PRAGMA user_version` plus `type, name, tbl_name, sql` from `sqlite_master`, ordered by type and name:

```sh
sqlite3 -bail rebuilt.sqlite < schema.sql
sqlite3 rebuilt.sqlite "PRAGMA user_version=26; PRAGMA integrity_check;"
```

## Notes for the importer

- `media_items.media_type` stores Flutter's `MediaType` enum name: `film`, `tv`, `music`, `book`, `game` or `unknown`. Flutter's `MediaType.fromString` turns any other value into `unknown`; Flutter's own tests store `'dvd'`. Keep the original string rather than rewriting it.
- Timestamps are `INTEGER` columns. The DAO tests write milliseconds since the epoch. Check each column against populated data before choosing a conversion.
- Booleans such as `deleted` are `INTEGER` with a default of 0.
