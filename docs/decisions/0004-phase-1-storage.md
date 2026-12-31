# 0004: Phase 1 storage foundation

Status: **accepted** (the owner closed Phase 1 on 2026-12-19). Date: 2026-12-18. Author: Paul Snow.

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
   - Schema 2 changes the full-text update triggers, and nothing else (item 18).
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
   - Flutter's SQLite comes from the Dart `sqlite3` package (3.4.0 in MyMediaScanner's lockfile). Its build hook doesn't define `SQLITE_DEFAULT_FOREIGN_KEYS`, so enforcement is off. `libsqlite3-sys`'s bundled build defines it as 1, so every connection `open()` makes turns foreign keys off explicitly. That is what keeps the behaviour the same.
   - The schema declares 10 `REFERENCES` clauses. The populated schema-26 fixture has no violations.
   - Sync can still apply child rows before their parents, and TMDB rows may have no local item (their `media_item_id` has no reference at all).
   - Turning enforcement on would therefore be a change in behaviour, not a fix. Revisit it only with sync tests (Phase 6).
   - **Stay on the rollback journal (decided 2026-12-18, with P1.5 in view).** A cleanly closed rollback-journal database is a single file. That is what activation's same-volume renames rely on. WAL would leave `-wal` and `-shm` files to move or checkpoint at every step. It also matches Flutter. Revisit only if measured write contention calls for it.

7. **Snapshot inspection never writes (P1.4, steps 1–2).** `inspect_snapshot` works like this:
   - It reads the file's bytes once, for the SHA-256 checksum and size.
   - It then opens the file through an SQLite `immutable=1` URI, so SQLite takes no lock and writes no journal or WAL file. That also means a backup on read-only media can be inspected.
   - Before opening, it refuses a non-empty `-wal` or `-journal` file beside the backup. `immutable=1` would ignore it, so a copy of a live database could pass with stale or torn content. Flutter's Backup screen writes with `VACUUM INTO` (`lib/data/services/backup_service.dart`), so a genuine backup never has one. A WAL-mode header with no `-wal` file is complete, and is accepted.
   - It checks, in order: the header, the application id, Flutter's `user_version` (26–27 only), SQLite's `integrity_check`, and every table and column of schema 27.
   - A missing table or column fails the inspection by name.
   - Unknown tables and columns become warnings that say they will not be imported. Rust schema 1 has nowhere to put them, and a genuine schema-26 or schema-27 backup has none.
   - Table names in the count queries come from our own schema, never from the snapshot.
   - The URI builder percent-encodes every byte outside `[A-Za-z0-9/._~:-]`. It is tested with spaces, `&`, non-ASCII letters, `?` and `#` in the file name (`#` only on Windows, which doesn't allow `?`). Windows drive paths get a leading `/`, which still needs checking on Windows.

8. **Staging import (P1.4, steps 1–4).** `import_snapshot(backup, workspace)` runs these steps:
   1. It inspects the backup first, so a refused backup creates nothing.
   2. It refuses an existing `staging.sqlite`.
   3. It copies the backup to `source.sqlite` and checks that copy's SHA-256 against the inspection, before and after the import.
   4. It builds a new Rust database at `staging.sqlite.partial`, deleting any left-over partial file first.
   5. It attaches the copy read-only (`immutable=1`) and copies the 19 tables in one transaction. The column lists come from our own schema. The `rowid` is not copied.
   - Flutter's triggers fill the external-content FTS5 index as rows arrive, and they index only live rows (`deleted = 0`). FTS5's `rebuild` would index soft-deleted items too, so it is **not** used. ARCHITECTURE §5's "rebuild derived FTS state" is met by the triggers. A plain `count(*)` on the FTS table reads the content table; the index's document count is in `media_items_fts_docsize`, which holds 7 in both the source and the staging copy.
   - Every table's values and storage classes (`typeof`) are compared in both directions with `EXCEPT`, and the row counts too. Any difference is a `Mismatch` naming the table.
   - Then come `integrity_check` and the FTS5 `integrity-check`. Rows found by `foreign_key_check` become relationship warnings. They are kept, not dropped.
   - The partial file is renamed to `staging.sqlite` only at the end, so an interrupted import is never mistaken for a complete one.
   - Nothing is written to `sync_log`, and pending sync state comes across unchanged.
   - The report is returned as a value. Storing a migration history belongs with the activation journal (P1.5).
   - Schema 27: until a Flutter-generated populated fixture exists, tests derive one from the schema-26 snapshot. They add the three indexes and set `user_version = 27`, which is all Flutter's 26→27 upgrade does. That test fixture is labelled as derived, not Flutter-generated.

9. **Worker, change log and the first repository (P1.3).**
   - **Worker.** `Database` gives one thread the connection.
     - `open` runs on the caller's thread, so a refused file is reported there.
     - `call(|conn| …)` runs work on the worker thread. Calls run one at a time in arrival order, so writes are serialised.
     - Dropping the `Database` lets queued work finish, then closes the connection and joins the thread.
     - Work is passed as closures over typed repository functions rather than a command enum. That keeps commands typed without a second layer.
     - Job cancellation and bounded progress come with the first long job.
     - `call` blocks its caller until the work finishes. Phase 2 must not call it from the UI thread: run it on a background executor and send the result back.
   - **Change log.** `sync_log::record_change` writes the outbound row inside the caller's transaction. `sync_log::logged_change` is the transaction helper (P1.2). It runs one statement, logs the change only if a row changed, and commits both together. Every repository mutation uses it, so none can commit without its log entry.
     - The payload is built from the row with `json_object`, so it can't drift from the stored values.
     - Key order is copied per entity from the payloads MyMediaScanner wrote into the fixture. That order is the mapper's order, not the DDL's: for `media_items`, `ownership_status` comes before the date columns.
     - Log IDs are UUID v7 (`uuid` with `v7`, MIT/Apache).
     - The byte-for-byte golden covers integers, nulls and plain and Unicode text. It also covers non-null REAL values, including whole numbers (`87.0` and `15.0` come out as `87.0` and `15.0` on both sides), and escaped quotes inside the nested JSON text. No fixture payload holds a backslash or a control character, so their escaping isn't covered yet.
     - One quirk is copied on purpose. `ShelfRepositoryImpl.removeItem` logs `position: 0` by hand while the row keeps its position, so a shelf-item delete payload says 0. A golden test found it. (Since 2026-12-31 the row's position is logged, as MyMediaScanner does now: record 0007, slice 3.)
   - **Repository.** `media_items` has `add`, `rename`, `soft_delete`, `list` and `search`.
     - Each mutation and its log row share one transaction.
     - A missing or already-deleted item changes and logs nothing.
     - Search matches each word as a quoted FTS5 string. Matching Flutter's own search semantics (prefixes, the 300 ms debounce) is Phase 2 work.
   - **Port traits.** Domain port traits wait until the first consumer (the Phase 2 collection screen) needs them. Defining them now would guess at their shape.

10. **Backup, restore and activation (P1.5).** Import and restore feed one activation mechanism.
    - **Closing.** `Database::close()` reports whether the connection really closed. Callers must close, not just drop, before a file moves.
    - **Backup.** `backup_to` runs on the worker and copies with SQLite's online backup API into `.partial`. It validates the copy and compares every table (values and `typeof`, both ways, ledger included) with the live database. Only then does it rename the copy. It never overwrites.
    - **Validation.** `validate_backup` never writes, because it opens with `immutable=1`. It refuses MyMediaScanner files (they go through import), foreign files, newer schemas and failed integrity checks. The user's file is only ever validated and copied. The copy is what gets opened.
    - **Staging a restore** (changed 2026-12-23). `stage_restore` writes the copy into a new file and flushes it. It used `std::fs::copy`, which also copies the permissions, so a write-protected backup restored to a library that couldn't be opened: found by trying it, with the good library already moved to `previous/`. A full disk here is now `DiskFull` too, and a library folder that can't be written is `ReadOnly`, not a fault of the backup. `preview_restore` then opens the staged copy as the library would be opened, which brings an older schema up to date, and counts what it holds. A backup that passes its checks but can't be opened is therefore found before the swap.
    - **Data directory.** `DataDir` derives every path from the data directory, so every rename stays on one volume:
      - `library.sqlite` is the active database;
      - `work/<name>/` holds one workspace per import or restore;
      - `previous/` keeps every replaced database and is never pruned automatically;
      - `activation.journal` exists only during an activation.
    - **Activation** works in this order:
      1. It refuses a staged path outside `work/`, an unfinished activation, and a `-journal` or `-wal` beside either file. SQLite would replay a stale journal into the newly renamed file.
      2. It writes and fsyncs the journal (the staged and previous paths).
      3. It moves the active file into `previous/`.
      4. It renames the staged file in.
      5. It removes the journal.
      - Each rename is followed by a directory flush. On Unix this is an fsync of the directory. On Windows, the directory is opened with `FILE_FLAG_BACKUP_SEMANTICS` and flushed with `sync_all` (`FlushFileBuffers`), in safe Rust (item 16).
    - **Recovery** decides only from the journal and which files exist:
      - If the active file exists, either nothing moved (rolled back) or the swap completed (rolled forward).
      - If it is missing, the staged file goes in (forward), or failing that the previous one comes back (back).
      - It is idempotent. `DataDir::open()` is the single startup entry point and recovers before it opens. Otherwise a swap stopped between the renames would leave no active file, and opening would create an empty library.
    - **Failpoints** are an argument to `activate`, not globals, because tests run in parallel. Removing the recovery step from `open`, or the stale-journal refusal, makes a test fail.
    - **Not yet covered:** a full disk (the planned test is `max_page_count` on the staging file, which needs a hook into the import), a full-volume rename failure, and Windows directory syncing.

11. **Settings and secrets (P1.6).**
    - **Settings.** Non-secret settings live in `settings.json` in the data directory, outside the database, so a restore leaves them alone, as MyMediaScanner's does.
      - The file is versioned. A newer or unreadable file is refused and never overwritten. Writes are atomic: temporary file, sync, rename.
      - `Settings` uses MyMediaScanner's keys and defaults (SOURCE_AUDIT §2), except that no collection view is chosen until you choose one, and `window_display`, `show_covers` and `detail_panel_width` are new (P2.2 and P2.5, record 0005 items 20, 23 and 25).
      - Values are normalised on read as well as write: text scale 1.0–1.6, speed 0.5–2.0 and preamp ±6 dB are clamped, unknown choices reset, and an empty GnuDB user means the default.
      - The split ratio and the theme family stay unchecked, as in MyMediaScanner.
      - `serde` and `serde_json` join the storage crate's runtime dependencies (MIT/Apache).
    - **Secrets.** `scanner_domain::secrets` holds the port, `SecretStore`, and `SecretKey` for the ten values that stay secret: eight API keys, `pg_password` and `tmdb.session_id`.
      - A `Secret` has a redacted `Debug` and no `Display`. That is the first piece of redacted logging (P1.1).
      - `save_secret` deletes on an empty value, as MyMediaScanner does.
      - `InMemorySecretStore` serves tests and development. The keychain adapter is deferred to Phase 9 (owner, 2026-12-18).
    - **Migration inventory.** Nothing is read from MyMediaScanner automatically. A new bundle ID can't read its preferences domain or its keychain items, and a sandboxed app can't read its container.

    | MyMediaScanner data | In Rusty Media Scanner |
    | --- | --- |
    | Database (19 tables) | Imported from a Backup-screen file (P1.4) |
    | 31 preference keys | Same keys and defaults in `settings.json` (the collection view has no default since P2.5); carried over only by a future explicit export and import from MyMediaScanner, otherwise set again |
    | `rip_library_bookmark` | Not migratable: security-scoped bookmarks belong to the app that made them. The user reselects the folder |
    | `sync_pull_cursor_txid` | Not copied. Sync starts with the source-compatible inclusive pull (ARCHITECTURE §6) |
    | Postgres host, port, database, user and TLS flags; `flac_binary_path`; `click_detection_sensitivity`; TMDB account ID, username and list ID | Moved out of secure storage into settings |
    | 8 API keys, `pg_password` | Re-entered by the user |
    | `tmdb.session_id` | Re-authorised with TMDB |
    | Legacy secure `rip_library_path` | Ignored. MyMediaScanner already copied it into preferences |

12. **Identity, paths and the exit-gate harness (P1.1, Phase 1 exit gate).**
    - **Identity.** `BUNDLE_ID` is `com.paulsnow.rustymediascanner`. `default_data_dir()` gives:
      - macOS: `~/Library/Application Support/<bundle ID>` (the sandbox container when sandboxed);
      - Windows: `%APPDATA%\Rusty Media Scanner`;
      - Linux: `$XDG_DATA_HOME` or `~/.local/share` plus `rusty-media-scanner`.
      A test checks that it never names MyMediaScanner.
    - **`rms-storage`.** This binary in the storage crate drives `DataDir` with these commands: import, list, search, check, add, rename, delete, backup and restore. Each command is a separate process, so each step is a restart that recovers first.
    - **The exit-gate test.** `tests/harness.rs` runs the whole cycle on a copy of the schema-26 fixture:
      - import;
      - query (a Unicode search);
      - mutate (add, rename, and soft-delete an imported item);
      - back up, add again, restore;
      - query and search again.
      It then compares the final database with the imported copy, table by table, values and `typeof`, both ways. Only the expected differences may appear: the soft-deleted item and the added album in `media_items`, and three pending rows in `sync_log`. It also checks that the imported copy is byte-for-byte unchanged and that the replaced library is kept. Removing the activation from `restore` makes the test fail.
    - **Review fixes in the same PR:**
      - `validate_backup` refuses a non-empty `-wal` or `-journal`, as the inspector does;
      - `recover` refuses to guess when the active, staged and previous files all exist;
      - the import writes `import-report.json` (counts, checksum and warnings only).
    - **Delete parity.** This was checked against `MediaItemRepositoryImpl.softDelete`. MyMediaScanner doesn't cascade to tags, shelf items or loans either: it marks the item and logs one full-row delete. One difference remains. MyMediaScanner re-logs a delete for an item that is already deleted, while Rust returns false and logs nothing. The UI doesn't offer that action, so it stays recorded rather than copied.

13. **Import controls, a full disk and logging (P1.3, P1.5, P1.1).**
    - **Controls.** `import_snapshot_with` takes `ImportOptions`:
      - `cancel` is checked after each table (since 2026-12-23 throughout, and by a restore too: record 0005 item 21);
      - `progress` is called once per table (19 calls, so it's bounded);
      - `page_limit` is a test hook that sets `max_page_count`, giving a real `SQLITE_FULL`.
    - **Failures.** A full disk becomes `ImportError::DiskFull`. Any failure after the staging file exists removes the partial file and its journal, so the workspace can be reused. That includes the last steps: the second checksum check and the report are done before the rename to `staging.sqlite`, and each has its own test. Removing the cleanup makes five tests fail.
    - **Backup.** `backup_to_with` takes a `BackupOptions` page limit in the same way. A full disk during a backup becomes `StorageError::DiskFull`, whether SQLite or the operating system reports it (`StorageError::is_disk_full`, shared with the import), and any failure removes the partial file. Before this, only a failed comparison cleaned up.
    - **Activation.** It writes and syncs the whole journal before it moves anything. So `recover` discards a journal cut short by a crash, leaving the library as it was. Before this, such a journal stopped the app from starting.
    - **Read-only data directory.** `open` names it with `StorageError::ReadOnly`, instead of returning SQLite's raw read-only-directory error.
    - **A real full volume** (macOS, `tests/full_volume.rs`). The test mounts a 4 MB HFS+ image with `hdiutil`, with no root needed, and fills it to a chosen free space.
      - **Import.** Two cases are tested: room to copy the backup but not to build the staging database, and no room even for the copy. Both stop with `DiskFull`, and the operating system's "no space left on device" maps to `DiskFull` too. Both leave no staging file, no partial file and no copy of the backup. The copy is the largest file, so it goes as well. Both succeed once space is freed.
      - **Backup.** A backup onto the full volume stops with `DiskFull` and leaves nothing behind. The library is unchanged.
      - **Activation.** Its renames need no new space.
    - **Logging.** (Done in Phase 2: record 0005, item 12.) There was no logging framework in Phase 1. Adding one with no consumer would guess at its shape. It comes with the app wiring in Phase 2 (`tracing` is the likely choice and needs a licence check). Until then, redaction rests on two things:
      - `Secret` has no `Display` and a redacted `Debug`;
      - storage errors carry counts, table and column names, and paths, never row values.
14. **The data model is documented, and unknown values are kept (P1.2).**
    - **The document.** [`DATA_MODEL.md`](../DATA_MODEL.md) records, for every column:
      - what MyMediaScanner writes;
      - the units;
      - the JSON shapes;
      - how its readers handle unknown values.
      A schema test fails on any undocumented column.
    - **The rule.** Enum-like columns are free text in the database, and sync pull writes remote values unchecked. So Rust keeps the stored text exactly as it is and applies MyMediaScanner's fallback only when reading. For example, a legacy `dvd` media type displays as unknown but stays `dvd`.
    - **The same rule for settings.** An unknown TMDB conflict policy becomes `preferLatestTimestamp`, as `TmdbConflictPolicy.fromName` does.
    - **MyMediaScanner findings,** listed in the document:
      - a rescan resets `rip_albums.gnudb_disc_id` to null (a bug);
      - three comments disagree with the code;
      - some IDs are not UUIDs.
    - **Fixture manifest.** Its millisecond list missed `media_items.synced_at`, `sync_log.attempted_at` and `tmdb_account_sync_items.last_pushed_at`. All three are now listed, and `verify.py` checks them.

15. **A schema-27 fixture written by MyMediaScanner (P1.4).**
    - **Where it came from.** `tests/fixtures/flutter-schema-27-populated/snapshot.sqlite` was written by the unchanged schema-26 generator in a scratch clone of MyMediaScanner `456c25d`. It holds the same synthetic data at schema 27.
    - **What it replaces.** The import and inspector tests use it in place of the copy derived by running the 26→27 upgrade SQL by hand.
    - **How it is checked.** Its manifest extends the schema-26 manifest and overrides only the version and the schema file, so one verifier checks both snapshots. Each snapshot fails the other's manifest on exactly those two checks.

16. **Windows file safety (P1.5, an owner's Phase 1 exit item).**
    - **Tests on Windows and Linux.** The storage crate has no GPUI dependency, so CI now runs its tests on `windows-latest` and `ubuntu-latest`. The job blocks merging, unlike the GPUI compile probes. It ran every storage test file on Windows, and all passed. `full_volume.rs` is macOS-only.
    - **Directory flush.** `sync_dir` on Windows opens the directory with `FILE_FLAG_BACKUP_SEMANTICS` (through `OpenOptionsExt::custom_flags`, no `unsafe`) and calls `sync_all`, which is `FlushFileBuffers`. Microsoft doesn't document that this makes a rename durable. It is the common pattern, and NTFS journals the rename's metadata anyway. Every activation in the Windows tests runs it without error. `MOVEFILE_WRITE_THROUGH` would need `unsafe` FFI. That belongs in the planned platform crate, if it is ever needed.
    - **Permissions.** The permission tests run on Windows: the read-only attribute for files, and an `icacls` deny rule for folders.
    - **A read-only folder.** Windows reports it as `CANTOPEN`, where macOS reports `READONLY_DIRECTORY`. So after a SQLite read-only or can't-open error, `open` checks whether a file can be created in the folder, and reports `StorageError::ReadOnly(folder)` if not. The check runs only after a failure. Other errors, such as a damaged file in a read-only folder, are reported as they are (tested), so the user isn't sent to fix permissions for a damaged file.
    - **Problems the Windows run found, all in the tests:** CRLF checkouts broke the data-model test's Markdown parsing, and a `?` in a test file name isn't a valid Windows name.

17. **The import preview (P1.4, ARCHITECTURE §6 step 5; an owner's Phase 1 exit item).**
    - **What it is.** `preview_import(staging, rip_library_root)` is a separate read-only step on the staging database (an `immutable=1` open). It runs after the import and before activation.
    - **What it reports:**
      - pending `sync_log` changes, sync conflicts, and TMDB rows (and how many of them are unpushed);
      - the rip library files: distinct album folders, CUE sheets and audio files of live albums.
    - **Three outcomes per path:** found; not on this computer (a backup can come from another computer, so this isn't proof of loss); and could not check (permissions or the sandbox).
    - **Only safe paths are looked up** (an allowlist; anything refused is reported as could not check). A backup may come from anywhere, and looking up a network path makes Windows sign in to that server, sending the user's credentials to whoever wrote the backup. So:
      - on every platform these are never looked up: a leading double separator (`\\server\share`, `//server/share`, `\\?\UNC\…`), a `?` or `??` component (`\??\UNC\…`), `..` (it could leave the rip library folder), and drive-relative `C:name` (it would replace the folder when joined on Windows);
      - on Windows also `:`, `?` or `*` inside names (stream and wildcard syntax), and any prefix but a drive in the standard library's parse. On macOS and Linux those characters are legal in album names and are looked up;
      - an absolute path in the other platform's form (`C:\…` read on macOS, `/…` read on Windows) is "not on this computer" without being looked up.
    - **A known limit.** A relative name starting with a letter and a colon (a folder named `U:Pop`) is refused on every platform, because on Windows it is drive-relative. It is reported as could not check, never as missing.
    - **No other filters needed.** `sync_conflicts` has no resolution column (resolved rows are deleted), so every row counts. `rip_tracks` has no `deleted` column; tracks follow their album's.
    - **What needs attention.** The list is derived from the database, because preferences and secrets aren't in backups:
      - select the rip library folder (when there are rip albums);
      - sync stays paused (when there are pending changes or conflicts);
      - sign in to TMDB again (when there are TMDB rows);
      - preferences start from defaults, and API keys are re-entered (always).
    - **Where paths go.** They stay in memory. `import-report.json` still holds counts only, and a test checks that.
    - **The harness.** `rms-storage import` prints the preview before activating and takes `--rip-library DIR`.
18. **Schema 2: one full-text update trigger (2026-12-19, found in Phase 2).** MyMediaScanner's schema has two `AFTER UPDATE` triggers on `media_items`: `media_items_fts_update` removes the old text from the index, and `media_items_fts_update_insert` adds the new. SQLite fires them newest first in practice (it doesn't promise an order), so the new text goes in before the old comes out. The removal then takes the words the two texts share, and the row's size entry.
    - **Effect:** any update to a live item, even one that changes no text (marking it synced, say), drops it from search. A ranked search (`ORDER BY rank`, as MyMediaScanner searches) over such a row fails with "database disk image is malformed". Shown with the `sqlite3` tool on a copy of the MyMediaScanner-written fixture, not in the app itself: after one no-op update, "Ünïcødé" finds nothing. The check in the app: edit any item, then search for a word of its title. Rust schema 1 had the same triggers, so every rename or delete through `rms-storage` damaged the index too. The existing tests only searched for a word the old title didn't have.
    - **Fix:** `migrations/0002_fts_update_trigger.sql` replaces the two triggers with one, which removes and then adds within its own body, so the order is fixed. It then refills the index from the live rows (`'delete-all'`, then an insert of the rows with `deleted = 0`). It never uses `rebuild`, which would index soft-deleted rows. A library changed under schema 1 is repaired when it next opens.
    - **Imports are not affected.** The importer fills its own index by inserting rows, so a damaged index in a MyMediaScanner backup isn't carried over (tested).
    - **Tests:**
      - `edits_keep_every_live_item_in_full_text_search`: rename, a no-op update, soft delete and restore, comparing the index word by word (`fts5vocab` instance tables) with a freshly filled one, and its size rows with the live rows;
      - `a_library_damaged_by_the_old_triggers_is_repaired_when_it_opens`;
      - `a_schema_1_backup_is_repaired_when_it_is_restored` (stage, activate, open);
      - `a_damaged_mymediascanner_index_is_not_carried_into_the_import`, which checks the staged file read-only before anything opens it;
      - the schema test names this as the only difference from schema 27 (3 triggers, not 4);
      - the rename tests in `repository.rs` and the harness also search for "homogenic", a word the old and new titles share.
      - Without the migration, the first five tests written for this fail; without its refill, both repair tests fail.
    - Whether to raise this with MyMediaScanner is the owner's call.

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

`crates/storage/tests/recovery.rs` stops activation after each stage and checks that recovery leaves exactly one complete library, the new or the old, with the replaced one kept, and that a second recovery does nothing. It also checks that backups are complete, validated and never overwritten, that validation refuses Flutter, junk and newer-schema files without writing, that import followed by activation keeps the previous library, that restore works and refuses a Flutter backup, that `open` recovers rather than creating an empty library, and that activation refuses stale journals and outside paths.

`crates/storage/tests/repository.rs` (including `close`) imports the fixture and checks, for every logged entity in all nine types, that the payload built from the imported row equals MyMediaScanner's newest payload byte for byte. It also covers:
- logging for add, rename and soft delete, and keeping search in step;
- that a failing log write rolls the change back (a test trigger makes the `sync_log` insert fail);
- eight threads calling the worker at once;
- a clean close and reopen;
- refusal of a Flutter database.

`crates/storage/tests/import.rs` checks every manifest fact against the staging database: counts, exact and JSON values, nulls, media types, soft deletes and Unicode FTS matches. It also checks that a soft-deleted title can't be found and that the index holds exactly the live items. The tests cover schema 26 and derived schema 27, a repeat import giving identical databases, no overwriting, replacing a left-over partial file, no staging file from a refused backup, and keeping orphaned references. Mutation checks: adding an FTS5 `rebuild` fails the tests (a deleted item becomes searchable), and dropping one row during the copy is reported as a `Mismatch` by the value comparison itself.

Tests use temporary directories only and only ever copy the committed fixture. A mutation check showed that removing the Flutter refusal makes its test fail.

`crates/storage/tests/permissions.rs` (Unix file modes) covers permission failures:
- **A write-protected library.** It is refused at `open` with `StorageError::ReadOnly(path)`. SQLite opens such a file read-only without saying so; before the check, the failure surfaced as a raw "attempt to write a readonly database".
- **A read-only data directory.** Activation fails before writing its journal. The staged file stays, and the library is unchanged.
- **A read-only backup folder.** The backup fails and leaves nothing in the folder.

On Windows the same tests use the read-only attribute for files and an `icacls` deny rule (Everyone may not add files or folders) for folders. The rule is removed afterwards.

## Open

- A logging framework: moved to Phase 2 (owner, 2026-12-19; record 13).
- P1.1 asks for formatting. The owner decided (2026-12-19) to format the workspace with `cargo fmt` in one formatting-only PR, with a CI check afterwards.
