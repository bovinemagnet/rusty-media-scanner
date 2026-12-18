# 0004: Phase 1 storage foundation

Status: **proposed**. Date: 2026-12-18. Author: Paul Snow.

## Context

Phase 1 (P1.1–P1.6 in the [implementation plan](../IMPLEMENTATION_PLAN.md)) needs a database the Rust app owns. That database must also take an import of a Flutter schema-26 or schema-27 backup without losing data. [ARCHITECTURE.md](../ARCHITECTURE.md) §4 already picks `rusqlite` with bundled SQLite behind a worker. This record covers the choices made when that crate was created.

Phase 1 started on the owner's instruction on 2026-12-18. At that point the Phase 0 unplug and VoiceOver checks were still open and Phase 0 was not signed off (see STATUS.md).

## Decisions

1. **One storage crate, `scanner-storage` (`crates/storage`).** It is the only crate that depends on SQLite. The domain crate stays free of database drivers: it will hold the port traits, and the storage crate will implement them.
2. **`rusqlite` =0.43.0 with `bundled` and `backup`.**
   - `bundled` compiles SQLite 3.54.1 into the app, so it doesn't depend on the system's SQLite. `libsqlite3-sys` 0.40.0's build script enables FTS5.
   - `backup` exposes SQLite's online backup API, which P1.5 will use for consistent backups.
   - Both crates are MIT, and `cargo deny check` passes with no `deny.toml` change.
   - `thiserror` 2 supplies the typed errors.
3. **Rust schema version 1 is MyMediaScanner schema 27, unchanged.** `migrations/0001_initial.sql` is the Drift `onCreate` output from `tests/fixtures/flutter-schema-27/schema.sql`: 19 tables, the FTS5 table, 4 triggers and 13 indexes.
   - Keeping the same tables lets the importer copy column for column, and lets a later comparison check values field by field.
   - Later Rust migrations may change the schema. That doesn't make the files interchangeable with Flutter's: there is no promised reverse migration (ARCHITECTURE §6).
4. **The Rust schema has its own version record, separate from Flutter's version number.**
   - Applied migrations are recorded in `schema_migrations` (version, name, `applied_at` in Unix milliseconds, matching the source's timestamp unit).
   - `PRAGMA user_version` mirrors the newest Rust version.
   - The importer will read Flutter's `user_version` (26 or 27). It never reads it as a Rust version.
5. **Each Rust database is marked with `PRAGMA application_id = 0x524D5331` ("RMS1").** Flutter's databases have id 0. `open` refuses three kinds of file before writing anything:
   - a file with id 0 that already has tables, such as a Flutter database, which must go through the importer and is never converted in place;
   - a file with any other non-zero id, which belongs to another application;
   - a newer schema than the build supports.
   - A test checks that a refused Flutter copy is left byte-for-byte unchanged.
6. **Pragmas match Flutter for now.** Drift sets none, so foreign keys are not enforced and the journal is the rollback (`DELETE`) journal.
   - The schema declares 10 `REFERENCES` clauses. The populated schema-26 fixture has no violations.
   - Sync can still apply child rows before their parents, and TMDB rows may have no local item (their `media_item_id` has no reference at all).
   - Turning enforcement on would therefore be a change in behaviour, not a fix. Revisit it only with sync tests (Phase 6).
   - WAL is left open for the database worker (P1.3). It changes the backup and activation steps (P1.5), so it must be decided with them.

7. **Snapshot inspection never writes (P1.4, steps 1–2).** `inspect_snapshot` works like this:
   - It reads the file's bytes once, for the SHA-256 checksum and size.
   - It then opens the file through an SQLite `immutable=1` URI, so SQLite takes no lock and writes no journal or WAL file. That also means a backup on read-only media can be inspected.
   - Before opening, it refuses a non-empty `-wal` or `-journal` file beside the backup. `immutable=1` would ignore it, so a copy of a live database could pass with stale or torn content. Flutter's Backup screen writes with `VACUUM INTO` (`lib/data/services/backup_service.dart`), so a genuine backup never has one. A WAL-mode header with no `-wal` file is complete, and is accepted.
   - It checks, in order: the header, the application id, Flutter's `user_version` (26–27 only), SQLite's `integrity_check`, and every table and column of schema 27.
   - A missing table or column fails the inspection by name.
   - Unknown tables and columns become warnings that say they will not be imported. Rust schema 1 has nowhere to put them, and a genuine schema-26 or schema-27 backup has none.
   - Table names in the count queries come from our own schema, never from the snapshot.
   - The URI builder percent-encodes every byte outside `[A-Za-z0-9/._~:-]`. It is tested with spaces, `&`, non-ASCII letters and `?` in the file name. Windows drive paths get a leading `/`, which still needs checking on Windows.

## Consequences and tests

`crates/storage/tests/schema.rs` checks:
- that a new database has exactly the schema-27 objects;
- the version record and that reopening is idempotent;
- that FTS follows inserts and deletes;
- the three refusals;
- that the committed snapshot never gains a journal or WAL file.

`crates/storage/tests/snapshot.rs` checks the inspector:
- the populated schema-26 snapshot against `manifest.json`, an independent oracle for row and soft-delete counts, with the file unchanged and no sidecar files afterwards;
- that an empty schema-27 database is accepted;
- refusal of newer, older, non-SQLite, missing, truncated, Rust and foreign files, and of a copy with a non-empty `-wal` or `-journal` beside it (an empty one, or a checkpointed WAL-mode file, is accepted);
- that damage only `integrity_check` can see (an index that no longer matches its rows) is reported;
- that missing tables and columns are named, and that unknown ones become warnings.

Mutation checks showed that both the integrity check and the URI encoding are needed for the tests to pass.

Tests use temporary directories only and only ever copy the committed fixture. A mutation check showed that removing the Flutter refusal makes its test fail.

## Open

- WAL or rollback journal, decided with the worker (P1.3) and the backup and activation steps (P1.5).
- A populated schema-27 fixture is needed before P1.4 can claim schema-27 import. Only the DDL exists today.
- P1.1 asks for formatting. The existing code isn't rustfmt-formatted, so a workspace-wide `cargo fmt` is the owner's call.
