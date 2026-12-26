# Phased implementation plan

Date: 2026-12-17. Status: Phases 0 and 1 closed by the owner (2026-12-19), Phase 2 on 2026-12-26, Phase 3 on 2026-12-27; Phase 4 is in progress. Current position: [STATUS.md](../STATUS.md). This plan implements the [PRD](PRD.md) using the [architecture and migration plan](ARCHITECTURE.md) and [source inventory](SOURCE_AUDIT.md).

## 1. Delivery strategy

Build vertical slices that can be demonstrated with real persisted data. Resolve the GPUI, migration and audio uncertainties early, then deliver an offline catalogue before integrations and specialist media work. Preserve full desktop parity as the destination; label intermediate releases by their actual scope.

The phase ordering assumes macOS first. Keep Windows/Linux compilation and adapter boundaries visible early, with full platform validation before those releases. Mobile remains on Flutter unless a later product decision changes the scope.

```mermaid
flowchart LR
  P0[0 Feasibility] --> P1[1 Foundation and data]
  P1 --> P2[2 Offline catalogue]
  P2 --> P3[3 Scanning and metadata]
  P3 --> P4[4 Organisation and interchange]
  P4 --> P5[5 Enrichment and insights]
  P4 --> P6[6 Sync compatibility]
  P3 --> P7[7 Camera and OCR]
  P4 --> P8A[8A Rip library]
  P8A --> P8B[8B Playback]
  P8A --> P8C[8C Quality analysis]
  P5 --> P9[9 Release and platform rollout]
  P6 --> P9
  P7 --> P9
  P8B --> P9
  P8C --> P9
```

Independent branches may proceed concurrently if staffing permits; this is a dependency map, not a requirement for parallel agents. Backend interfaces and fixtures must be agreed before splitting work.

| Phase | Principal output | Relative uncertainty | Milestone |
| --- | --- | --- | --- |
| 0 | Proven GPUI/native stack and compatibility corpus plan | High | Feasibility |
| 1 | Workspace, storage, migrations and safe importer | High | Foundation |
| 2 | Usable offline collection UI | Medium | Internal catalogue |
| 3 | Manual/USB scan-to-save and batch review | Medium | Catalogue alpha |
| 4 | Organisation, lending, imports and exports | Medium | Daily-use expansion |
| 5 | Remaining enrichment, discovery and reporting | Medium | Feature expansion |
| 6 | Flutter-compatible PostgreSQL and TMDB workflows | High | Connected beta |
| 7 | Camera and OCR adapters | High | Desktop capture |
| 8A–8C | Rip library, playback and verified analysis | High | Full desktop beta |
| 9 | Accessibility/performance hardening and packages | Medium/high by OS | macOS 1.0, then other desktops |

Do not assign firm dates from file count. Phase 0 should produce estimates per work package using prototype results, fixture coverage and available staffing. Track migrations, sync and audio as separate schedule risks; re-estimate after Phases 2 and 6.

## 2. Phase 0 — feasibility and executable baseline

**Depends on:** this planning baseline. **Requirements:** F17, N02–N06, N09; risk reduction for F03/F13/F15/F16.

### Work packages

- **P0.1 Source baseline:** preserve the inspected commit reference; inventory routes, all schema fields, preference/secure-storage keys and tests. Run relevant Flutter tests in a controlled checkout and capture representative workflows. Record existing failures rather than inheriting them as requirements.
- **P0.2 GPUI prototype:** open a macOS window with sidebar, retained text inputs, sortable/resizable virtual table, detail panel, dialog, image thumbnail and keyboard actions. Exercise 10,000 rows and 100,000-row stress data. Test text scaling, Unicode/IME, clipboard and focus after redraw/navigation.
- **P0.3 Dependency decision:** resolve GPUI/Kit as one graph; pin toolchain and lockfile. Record selected crates/revisions, feature flags, license obligations, build commands and component gaps. Prove minimal Windows/Linux builds on available runners, or record the blocker and owner before promising those platforms.
- **P0.4 Native spikes:** exercise packaged keychain access and a persistent macOS folder grant; prove camera frame capture and Vision OCR on a sample; compare candidate audio backends on FLAC/MP3, CUE seeking, ReplayGain and device interruption.
- **P0.5 Migration/algorithm reconnaissance:** create a synthetic schema-26 snapshot covering 19 tables. Extract wire-format, merge, CUE and audio verification fixtures; identify algorithms needing a Rust port or native dependency.
- **P0.6 Product decisions:** confirm platform order, minimum OS/architecture matrix and audio acceptance scope. Record reference hardware and performance budgets.

### Phase 0 progress

**Signed off by the owner on 2026-12-19**, after the unplug and VoiceOver checks.

| Package | Status | Evidence / remaining |
| --- | --- | --- |
| P0.1 | Done | Commit, schema, 19 tables, sync migrations 001–008 and 17 router branches verified at `10991ed`, then re-verified at `456c25d` (schema 27, 2026-12-18; source audit §1a); Flutter's large-library benchmark run; full Flutter suite run at `456c25d` with Flutter 3.50.1 (2026-12-18): 1,892 passed, 0 failed, 3 skipped because they need a live Postgres; preference and secure-storage keys inventoried in source audit §3a |
| P0.2 | Done | Prototype window and 17 interaction tests (keyboard navigation, an accessible add-item form, in-app text size 100–160%, 100,000-row toggle, IME composition, clipboard and display scale in the harness); in-memory query baseline recorded. Real-window keyboard, stress and form checks scripted through Kit's driver (`tests/real-window/check.py`, 74 steps, including scrolling to the end of 100,000 rows, the system clipboard and 160% text). a real Japanese IME and a visible-window keyboard pass with real macOS key events passed (2026-12-18); VoiceOver was run by the owner (2026-12-19) |
| P0.3 | Done | Toolchain, Kit 1.0.0 → gpui 0.3.0 and lockfile pinned; [decision record 0001](decisions/0001-phase-0-gpui-stack.md); Windows and Linux compile in CI (run 50126523353); licence inventory recorded and enforced by `deny.toml` in CI; decision record accepted (2026-12-19) |
| P0.4 | Done (packaged keychain deferred to Phase 9) | [Decision record 0003](decisions/0003-phase-0-native-spikes.md) (accepted); spikes in `spikes/`. FLAC/MP3 decoding, CUE seeking, ReplayGain tags, output devices, Vision OCR (byte-identical to Flutter's path) and the keychain (login keychain works; the data-protection keychain needs a signing identity) are proven. The owner accepted `symphonia` (MPL-2.0), one platform crate allowed `unsafe` and the sandbox (2026-12-18). The folder grant (bookmark restored after a relaunch) and camera (a frame through AVFoundation, virtual camera) checks passed, run by the owner on 2026-12-18; a default-device switch is measured (the stream follows the default), and the owner ran the physical unplug (2026-12-19); packaged keychain access is deferred to Phase 9 by the owner |
| P0.5 | Done (AccurateRip port licence deferred by the owner to before the port) | Barcode normalisation ported with tests; exact schema-26 DDL generated by Drift in `tests/fixtures/flutter-schema-26/` (19 tables, FTS5, verified rebuild) and schema-27 DDL in `tests/fixtures/flutter-schema-27/` (schema 26 plus three indexes, checked in CI); populated synthetic snapshot of all 19 tables in `tests/fixtures/flutter-schema-26-populated/`, written by Flutter's repositories and checked against a manifest in CI. sync merge, conflict, key-case and wire-format golden fixtures in `tests/fixtures/flutter-golden/sync/`. CUE golden fixtures in `tests/fixtures/flutter-golden/cue/`; audio golden fixtures in `tests/fixtures/flutter-golden/audio/`; algorithm inventory in [decision record 0002](decisions/0002-audio-and-cue-algorithm-inventory.md) (proposed; the owner must confirm the AccurateRip port's licence) |
| P0.6 | Done | Platform order, macOS scope (current release, Apple Silicon), app name, audio parity goal and docs policy decided 2026-12-17 (see PRD §10). Reference hardware confirmed 2026-12-18: Apple M4 Pro, macOS 27.2.1. Performance budgets are PRD N02–N06, with the Phase 0 query baseline recorded. Bundle ID confirmed: `com.paulsnow.rustymediascanner` |

**Exit gate:** a runnable prototype and written decision record with demonstrated text input, table performance, one accessible form, native feature results and an actionable gap list. No unproven critical GPUI capability is silently assumed. Prototype code may be replaced once the dependency decision is made.

## 3. Phase 1 — Rust foundation and data safety

**Depends on:** Phase 0 dependency and platform decisions. **Requirements:** F03/F17, N01/N07–N09.

### Work packages

- **P1.1 Workspace:** desktop composition root, domain/storage/UI crates, formatting/lints and locked CI builds. Establish typed errors, redacted logging, configuration paths and application identity separate from Flutter.
- **P1.2 Domain/schema:** model media items and all dependent entity IDs; document exact enums, nullable values, JSON fields and units. Add the initial Rust schema, explicit version ledger, FTS5, indexes and transaction helpers.
- **P1.3 Repositories/jobs:** database worker and typed commands/queries; atomic record-and-outbound-log writes; job cancellation, bounded progress and runtime shutdown.
- **P1.4 Importer:** implement schema-26 and schema-27 read-only snapshot inspection, staging conversion, canonical comparisons and migration report. Preserve all 19 tables even where UI arrives later. Keep outbound sync paused.
- **P1.5 Recovery:** consistent backup, validated staged restore, activation journal and rollback. Implement unsupported-version, damaged input, disk-full and crash paths before enabling routine import.
- **P1.6 Preferences/secrets:** versioned non-secret settings; secure-storage adapter; inventory what can migrate and what needs re-entry/reselection.

### Phase 1 progress

Started 2026-12-18 on the owner's instruction, with Phase 0's unplug and VoiceOver checks still open. **Closed by the owner on 2026-12-19**, after the four exit-scope items below were merged (#40–#43) with the follow-ups in #44.

| Package | Status | Evidence / remaining |
| --- | --- | --- |
| P1.1 | Done (closed 2026-12-19) | `crates/storage` (`scanner-storage`) with typed errors; [decision record 0004](decisions/0004-phase-1-storage.md); application identity (`BUNDLE_ID`) and `default_data_dir()` per platform; `Secret` with redacted `Debug`. Moved: a logging framework with redaction to Phase 2 (P2.1); formatting done by a workspace `cargo fmt` (owner, 2026-12-19). |
| P1.2 | Done (closed 2026-12-19) | Rust schema 1 = Flutter schema 27 (19 tables, FTS5, 4 triggers, 13 indexes), own `schema_migrations` ledger, `application_id` guard; [`DATA_MODEL.md`](DATA_MODEL.md) documents every column's value set, units, JSON shape and unknown-value handling, and a test keeps it complete; 8 tests in `crates/storage/tests/schema.rs`. Transaction helper `sync_log::logged_change` (statement and log entry in one transaction). Nothing left. |
| P1.3 | Done (closed 2026-12-19) | `Database` worker (one thread owns the connection; serialised calls; clean shutdown on drop); `sync_log::record_change` writes Flutter-format payloads in the caller's transaction for all nine logged entity types, byte-identical to the fixture's Flutter payloads; `media_items` repository (add, rename, soft delete, list, search); 6 tests (record 0004). Import cancellation and bounded per-table progress (`ImportOptions`). Moved: repositories for the other tables, and domain port traits, arrive with their features (owner, 2026-12-19). |
| P1.4 | Done (closed 2026-12-19) | Read-only snapshot inspector (`inspect_snapshot`): `immutable=1` open, SHA-256, schema 26–27 gate, integrity check, schema-27 table/column check, per-table and soft-delete counts, unknown-field warnings, refusal of copies with unapplied `-wal`/`-journal` content; 11 tests against the populated schema-26 fixture and its manifest (record 0004). Staging import (`import_snapshot`): checksummed copy, one-transaction copy of 19 tables into a fresh Rust database, FTS filled by Flutter's triggers, per-value `typeof` comparison both ways, integrity/FTS/foreign-key checks, atomic rename from `.partial`; 7 tests against every manifest fact (schema 26 and derived 27). `import-report.json` saved in the workspace. Activation is done in P1.5. A schema-27 snapshot written by MyMediaScanner (`tests/fixtures/flutter-schema-27-populated/`) replaced the derived copy. Import preview (`preview_import`): pending changes and conflicts, TMDB rows, rip library paths (found, not on this computer, could not check, needing the folder) and what needs attention. `rms-storage import --rip-library DIR` prints it. Nothing left. |
| P1.5 | Done (closed 2026-12-19) | A full disk during import or backup stops cleanly (`DiskFull`, partial removed), checked on a real full volume too (macOS disk image); a journal cut short by a crash is discarded; permission failures on Unix stop with an error and change nothing (a write-protected library or a read-only data directory is `ReadOnly` at open); `Database::close`; `backup_to` (online backup to `.partial`, validated and compared table by table, never overwrites); read-only `validate_backup`; `DataDir` (one volume: `library.sqlite`, `work/`, `previous/`, `activation.journal`) with `import`, `stage_restore`, journalled `activate` and file-based `recover`; `open` recovers first; 8 crash/restore tests with failpoints at every stage (record 0004). Windows: storage tests run (and block) on `windows-latest`; directory flush via `FILE_FLAG_BACKUP_SEMANTICS`; permission tests with the read-only attribute and `icacls` (record 0004 item 16). Moved: the unsupported-version screen to P2.4 (owner, 2026-12-19). |
| P1.6 | Done (closed 2026-12-19) | Versioned `settings.json` (MyMediaScanner keys and defaults, normalised on read and write, atomic writes, refused if newer or damaged, untouched by restore); `SecretStore` port, `Secret` with redacted `Debug` and an in-memory store in the domain crate; migration inventory in record 0004; 8 tests. Moved: the keychain adapter to Phase 9 (owner, 2026-12-18). Not scheduled: an explicit settings export/import from MyMediaScanner. |

**Validation:** fixture round trips, foreign-key/relationship checks, FTS deletion regressions, pending state preservation, repeat import, failed activation and interrupted migration. Verify the source snapshot checksum remains unchanged.

**Exit gate:** a command-driven test harness can import, query, mutate, back up, restore and restart a complete fixture without unexplained differences. No user data is opened for in-place conversion.

**Exit-gate evidence (2026-12-18; accepted with the phase exit, 2026-12-19):** the `rms-storage` harness and `crates/storage/tests/harness.rs` cover the full cycle on the schema-26 fixture, each step in its own process. Only the expected differences appear, and the imported copy is unchanged. Media-item mutations only; schema 27 is covered by a derived fixture in `import.rs`. Open items are listed under record 0004's Open section.

**Phase 1 exit scope (the owner's decision, 2026-12-18):** these four must be done before Phase 1 closes:
1. the import preview (missing media paths, settings needing attention): done in #43 (`preview_import`, record 0004 item 17);
2. a schema-27 fixture generated by MyMediaScanner: done in #40 (record 0004 item 15);
3. Windows file safety (permission failures and directory sync): done in #42 (record 0004 item 16);
4. a test on a really full volume: done in #41 (record 0004 item 13).

All four are done; the owner closed Phase 1 on 2026-12-19.

**The owner's decisions on the leftovers (2026-12-19):**
- a logging framework moves to Phase 2, with the app wiring (record 0004 item 13);
- the unsupported-version screen moves to P2.4;
- repositories for the other tables, and domain port traits, arrive with their features;
- the workspace is formatted with `cargo fmt` in one formatting-only PR, and CI then checks formatting.

## 4. Phase 2 — offline collection vertical slice

**Depends on:** Phase 1. **Requirements:** F01/F02/F03/F17, N02–N07.

Started 2026-12-19, when the owner closed Phase 1. Closed by the owner on 2026-12-26. Decisions: [record 0005](decisions/0005-phase-2-collection.md).

**Progress:** P2.2 has its first slice: `--data-dir DIR` shows a real library in the window, read-only, loaded once in the background and queried in memory. A failed open shows the error and never demo rows (record 0005). The second slice gives the table MyMediaScanner's columns and sorts, newest first by default, without the wishlist. The third searches a library's full-text index as MyMediaScanner does, best match first; it found and fixed MyMediaScanner's full-text update triggers (Rust schema 2). The fourth adds MyMediaScanner's year, rating and genre facets. The fifth adds its sort menu. The sixth adds its grid of cards, with placeholders where the covers will go. The seventh shows covers in the grid and the detail panel, off until they are turned on, with bounded disk and memory caches (item 23). P2.3 has three slices: delete an item and restore it from Trash; add an item by hand and edit one; the rating, the review and the rest of the detail panel. P2.1 has its log with redaction. P2.4 has four slices, which cover its plan: the storage seams for the data screens; start-up (the default library, a welcome screen that creates nothing until asked, `--demo`, refusal screens and the recovery notice); importing a MyMediaScanner backup from the window, with a preview; and backing up and restoring from the window. P2.5 has six slices: the measurements against N02–N05 (record 0005 item 19), the window's place and size, the view and the text size kept between launches (item 20), an import or a restore that stops at once when cancelled (N06, item 21), a backup that does too (item 22), covers measured (item 24), and the theme and the detail panel's width (item 25).

### Work packages

- **P2.1 Shell/design system:** themed sidebar, typed navigation, menus/actions, error/empty/loading states, dialogs and retained input wrappers. A logging framework with redaction (moved from P1.1, owner, 2026-12-19).
- **P2.2 Browse/search:** table and cover grid, indexed search/facets/sort, paged query model, selection, master/detail resizing and keyboard navigation.
- **P2.3 CRUD/detail:** manual add, metadata form, ratings/reviews, source metadata display, edit, soft delete and restore. Persist the complete media-item model; advanced field workflows can arrive in Phase 4.
- **P2.4 Onboarding/data UI:** import preview/report and activation, backup/restore controls, settings and recovery messages, and the unsupported-version screen for a newer library (moved from P1.5, owner, 2026-12-19).
- **P2.5 State/scale:** persist window/view settings, bound image caches, discard stale queries and measure startup/search/scrolling.

**Validation:** import → find → edit → delete/restore → restart; keyboard-only forms; Unicode and scaled text; offline operation; data/FTS equality after mutations. Test cold and warm cover-cache states.

**Exit gate:** a user can maintain an imported collection entirely offline without a developer console. F01–F03 and catalogue performance targets have recorded results.

**Exit-gate evidence (gathered 2026-12-24; the owner closed Phase 2 on 2026-12-26):** items are those of record 0005, "real window" is `tests/real-window/check.py`, which CI runs on macOS.

| Clause | Evidence | State |
| --- | --- | --- |
| Import → find → edit → delete/restore → restart | Real window: an import from the window, on a first run and over a library; edits, deletes, restores and adds, checked again after a restart, with the `sync_log` rows in order (items 11, 13, 16, 17) | Done |
| Offline operation (N07) | Covers are the only network access, and are off until turned on (item 23) | Done |
| Data and full-text index agree after changes | Storage tests compare the index with a fresh one, word by word, after edits, deletes and restores (`repository.rs`) | Done |
| Keyboard-only forms, Unicode, scaled text | Window tests, and the real window for typing and the clipboard; VoiceOver on the newer screens was left to the owner, who closed the phase without saying what it showed, so no outcome is recorded | Closed by the owner, 2026-12-26 |
| Import, backup and restore without a console | Real window, with the file panels answered by the script (items 17 and 18). Seen with a computer-use client (2026-12-24), not by the owner: both macOS panels open, the save panel suggests the name and starts in the home folder, and Cancel changes nothing. The owner (2026-12-25) chose a backup to import and saved two in the panels; the backups pass SQLite's checks and hold the same rows as the library. A restore opens the same panel as an import; the test library has no record of one finished through it | Done |
| Menus and quitting (P2.1) | A menu bar, Quit and quitting with the window (item 16); real window: the keys for Quit end the app. Seen with a computer-use client (2026-12-24), not by the owner: Quit, also with a dialog or a file panel open, Select All, Undo and Redo work from the menu bar. No outcome is recorded for Cut, Copy and Paste from the menu | Done |
| Cold and warm covers | Tests of kept, missing, damaged and unreachable covers (item 23) | Done |
| F01 | Create, read, edit, delete and restore, ratings and reviews; the remaining fields' own screens are Phase 4 (P2.3) | Done for this phase |
| F02 | Search, facets, sort, keyboard selection, table and grid (items 1–10); the view, the window, the panel's width and the theme come back (items 20 and 25) | Done |
| F03 | Phase 1's exit, and item 17 | Done |
| N02, N03, N04 and N05 without covers, N06 for an import and a restore | Items 19 and 21 | Recorded |
| N04 and N05 with covers, N06 for a backup | Items 22 and 24. Peak RSS decides N05 and is under 400 MiB; the peak footprint with covers is up to 474 MiB | Recorded; footprint accepted by the owner, 2026-12-24 |

Gaps found while gathering this, decided by the owner on 2026-12-24:
- **The detail panel's width** is kept between launches (item 25).
- **Light or dark** is kept, and starts with the system's setting, as in MyMediaScanner (item 25).
- **The table comes first** while covers are off at first (item 10).

## 5. Phase 3 — acquisition, metadata and batch workflow

**Depends on:** Phase 2. **Requirements:** F04–F06; first part of F05 provider coverage.

Closed by the owner on 2026-12-27, without a real USB scanner having been tried. Slices and decisions: [record 0006](decisions/0006-phase-3-acquisition.md).

### Work packages

- **P3.1 Barcode intake:** port normalisation/validation and duplicate rules; implement manual and USB scanner targets with terminator/debounce handling and explicit focus.
- **P3.2 Provider framework:** transport timeouts/cancellation, credential access, cache, rate limits, backoff, circuit breaking, candidate/result types and provenance. Implement initial MusicBrainz/Cover Art Archive, Open Library and UPCitemdb flows in source routing order. TMDB, Discogs, Google Books and the keys moved to P5.1 (owner, 2026-12-26).
- **P3.3 Review/save:** title search, candidate disambiguation, editable confirmation, ownership target, cached/offline/no-result states and duplicate decision. No remote-first option until Phase 6 supplies its real implementation.
- **P3.4 Batch:** persistent queue, statuses, within-batch duplicates, undo/redo, candidate review, bulk save, partial failure and session history.
- **P3.5 Missing artwork:** individual/batch missing-cover recovery with progress and preservation of explicit user choices.

**Validation:** barcode/mapper fixtures; hardware scanner input; 429, timeout and offline tests; late lookup after changed selection; repeated scan; quit/restart with unresolved queue; bulk save interruption. Provider tests default to fixtures, with a small isolated live smoke test.

**Exit gate / catalogue alpha:** import, manual/USB scan, candidate review, collection save and batch recovery are useful end to end. Publish a precise list of incomplete parity features with the alpha.

**Exit-gate evidence (gathered 2026-12-26; the owner closed Phase 3 on 2026-12-27):** slices are those of [record 0006](decisions/0006-phase-3-acquisition.md), "real window" is `tests/real-window/check.py`, and "window tests" are those in `apps/desktop/src/app.rs`. The tests use made-up answers. Each service was also asked a few times for real, by hand (record 0006, "The first real requests").

| Clause | Evidence | State |
| --- | --- | --- |
| Barcode and mapper fixtures | Barcodes: MyMediaScanner's cases for normalising and telling their type, and check digits (`scanner_domain::barcode`). Answers: made-up ones for each service, whose kept JSON is compared with MyMediaScanner's, key by key (`musicbrainz`, `open_library`, `upcitemdb`; `crates/storage/tests/batches.rs` and `barcode_cache.rs`) | Done. No real answer is kept as a fixture |
| Import | Phase 2's exit. A batch and kept answers from MyMediaScanner are read and go on here (slices 2 and 8) | Done |
| Manual scan | Leading zeroes, double Enter, a late answer, a scan with the focus elsewhere, small windows and large text (slice 1); real window | Done |
| USB scan | A scanner is a keyboard that ends with Enter, and the tests type as one does | No real scanner has been tried. The owner closed the phase knowing that, 2026-12-27 (question 6) |
| Candidate review | One of several is chosen, fetched, edited and saved, also from the keyboard only (slice 3); in a batch (slice 8). MusicBrainz' real answers were read, and one of several fetched | Done. Not tried in the window with a real service |
| Collection save | The collection or the wishlist, the duplicate question, edits kept (slice 3); real window: what was stored is read back | Done |
| Batch recovery | Quit and restart with work left; a save stopped at each point and restarted, with nothing saved twice (slices 8 and 9); real window | Done. A power failure wasn't tried |
| Missing covers (P3.5) | One item and all, stopped, and with trouble in the middle (slice 10); real window, without a network | Done for music and books, on made-up answers; a real cover arrived |
| 429, timeout and offline | Tests of each service's rests, spacing and timeouts, and of the words for each (slices 2, 4 and 6a). MusicBrainz' real 503s are waited out | Done |
| Late lookup after a changed selection; repeated scan | The latest scan is the one answered; the same code within 300 ms is one scan (slices 1 and 2) | Done |
| Offline operation (N07) | Lookups and covers are off until turned on, and everything else works without them; the real window runs with no way out | Done |
| Live smoke test | `crates/integrations/tests/live.rs`, run by hand on 2026-12-26: MusicBrainz, the Cover Art Archive, Open Library and UPCitemdb | Done. MusicBrainz was overloaded that day. Since the app waits for it, its part passed once from end to end, and was refused as busy on two other tries |
| F04 | Slice 1 | Done, but not tried with a real scanner |
| F05 | MusicBrainz, the Cover Art Archive, Open Library and UPCitemdb; title search; where an answer is from; the cache | Phase 3's part is done. TMDB, Discogs and Google Books are in Phase 5 (owner, 2026-12-26) |
| F06 | Duplicates against the library and the batch, undo and redo, restart, partial save, history (slices 8, 9 and 11) | Done |

**What MyMediaScanner's scanning has and this doesn't yet** (compared by reading its screens at the audited commit):

| Missing | When |
| --- | --- |
| TMDB: a film's or series' own title, year, description, cover and rating, an IMDb ID, and its choices | Phase 5, after question 9 |
| Discogs, for music that MusicBrainz doesn't have | Phase 5, after question 10 |
| Google Books, before Open Library | Phase 5 |
| A screen for the services' keys | Phase 5 |
| "Look up as", which switches CD, DVD/Blu-ray, TV, book and game on and off for a lookup, and its ISBN mode, which takes any barcode for a book's. Here the barcode's own shape decides | Not planned yet. It matters most once TMDB is there |
| In a batch: filters (all, needs review, confirmed, saved), covers beside the items, and the share that was matched. Here the counts are one line of text | Not planned yet |
| Games from IGDB, series from TVDB, and more details from TheAudioDB and fanart.tv | Phase 5 |
| Saving to TMDB only, or to both, and its watchlist and favourites | Phase 6 |
| The camera, and reading a cover's text | Phase 7 |
| Missing covers of films, TV and games | With their services |

## 6. Phase 4 — organisation, lending and interchange

**Depends on:** Phase 3. **Requirements:** F07/F08, local portions of F09/F10.

Proposed slices, and what the owner has to decide first: [record 0007](decisions/0007-phase-4-organisation.md).

### Work packages

- **P4.1 Organisation:** tags, ordered shelves, locations, series and their relationships; multi-selection/bulk editing, saved searches and stable reorder behaviour.
- **P4.2 Personal tracking:** wishlist/owned conversion, purchase/condition fields, progress/completion and relevant filters.
- **P4.3 Lending:** borrower management, lending/return history, due dates, overdue badges and notification permission handling.
- **P4.4 Maintenance:** dedupe review, trash retention/purge with explicit confirmation and relationship-safe deletion; no merging solely because titles match.
- **P4.5 Interchange:** source-compatible native collection import/export plus Discogs CSV, Goodreads CSV, Letterboxd CSV and Trakt JSON import. Preview, duplicate policy, row errors and cancellation precede committing changes.
- **P4.6 Local dashboard:** counts, random selection and basic collection/lending summaries using query services.

**Validation:** relationship and ordering fixtures; loan lifecycle across restart; trash/restore with joins; malformed/quoted/Unicode CSV; partial import recovery; round-trip loss report for formats that cannot represent every field.

**Exit gate:** collection organisation, lending and the listed interchange formats work on real persisted data, with no silent record drops.

## 7. Phase 5 — provider parity, recommendations and reporting

**Depends on:** Phase 4 and Phase 3 provider framework. **Requirements:** remaining F05, F09/F10.

### Work packages

- **P5.1 Remaining providers:** the keys' storage and settings screen; TMDB, Discogs and Google Books, moved from P3.2 (their terms: record 0006, questions 7, 9 and 10); TVDB, IGDB/Twitch token lifecycle, TheAudioDB, fanart.tv and existing valuation adapters; source-compatible merge precedence and user-edit protection.
- **P5.2 Discovery:** recommendations/taste profiles, wishlist suggestions, current value/history semantics and valuation reports. Preserve source explanations and unknown/unavailable values.
- **P5.3 Insights:** collection growth, media distribution, loan statistics and export; connect rip coverage after Phase 8A.
- **P5.4 Sharing/printing:** static HTML export with assets and escaped user content; PDF labels, print/open/save integration and CSV/JSON reporting.

**Validation:** provider response/auth/error fixtures, scoring/ranking golden cases, currency/unknown-value behaviour, deterministic exports, hostile markup escaping, PDF page/label dimensions and physical barcode readability.

**Exit gate:** every source provider and report has a tested adapter or an explicitly recorded upstream availability issue; charts match underlying query totals. The rip coverage chart remains gated on Phase 8A.

## 8. Phase 6 — PostgreSQL and TMDB interoperability

**Depends on:** Phase 4 entity coverage and Phase 3 provider framework. **Requirements:** F11/F12, N01/N08.

### Work packages

- **P6.1 Protocol specification:** extract table/column allow-lists, key mapping, JSON casing, timestamps, tombstones, merge/tie rules, cursor/horizon and schema requirements into fixtures and a decision record.
- **P6.2 PostgreSQL transport:** TLS, connection health, migrations/version detection, safe queries and retries. Apply test-server migrations 001–008; production server changes remain an explicit setup operation.
- **P6.3 Sync engine:** nine-table push/pull, relationship ordering, transactional logs, inclusive cursor overlap, durable conflicts and blocked pushes. Preserve unsent local work through crash/retry.
- **P6.4 Sync UI:** configuration/test connection, status/progress, actionable errors, logs, conflict review and safe retry.
- **P6.5 TMDB:** connect/disconnect, account import, bridge records and buckets, list operations, local/remote-first saves, watchlist/favourites/ratings, ownership mirroring, pending write retries and conflict handling.
- **P6.6 Migration resumption:** verify account/server identity, create Rust device identity, reconcile missing cursors and preserve pending intent. Test re-authentication and account switching without replay into the wrong account.

**Validation matrix:** Flutter→Rust and Rust→Flutter create/edit/delete; tag/shelf joins; concurrent edit within/outside threshold and equal timestamp; unresolved conflict across restart; invalid payload; no permission; clock skew; out-of-order transaction commits; disconnect during push/pull; idempotent replay. TMDB uses fixtures and an isolated live account for authentication/write confirmation.

**Exit gate:** both clients converge on the same expected state against a disposable PostgreSQL instance. No cursor advancement loses rows/conflicts and no failed remote operation is shown as successful. TMDB local and remote state remain distinguishable.

## 9. Phase 7 — camera and OCR

**Depends on:** Phase 3 and Phase 0 native spikes. **Requirements:** F13/F17.

### Work packages

- **P7.1 Camera service:** enumerate/select devices, acquire/release capture, permission UX and bounded preview frames. Stop capture when leaving the screen.
- **P7.2 Barcode recognition:** decode frames off the UI thread; throttle repeats; feed the existing scan state machine and confirmation flow.
- **P7.3 Cover OCR:** file input and camera capture, macOS Vision adapter, recognition confidence/text review and metadata search handoff.
- **P7.4 Other desktops:** implement/test the chosen camera and Tesseract adapters with packaged native dependencies and language data.

**Validation:** real cameras, denied/revoked permission, no device, unplug/reconnect, low light, multiple visible barcodes, duplicate frames, rotated covers, low confidence and oversized images. UI remains responsive throughout.

**Exit gate:** each shipping platform has demonstrated camera and OCR workflows; missing platform adapters cannot be hidden by the presence of manual entry.

## 10. Phase 8 — rip library and music

### Phase 8A: library, artwork and safe metadata editing

**Depends on:** Phase 4 and Phase 0 folder/audio decisions. **Requirements:** F14 and rip portion of F10.

- **P8A.1 Discovery:** persistent roots and access grants; incremental scanning; albums/tracks/metadata/artwork; handling corrupt, moved, duplicate and missing files.
- **P8A.2 Matching/UI:** album grid/table/detail, filters/health, match/unmatch to physical collection and coverage metrics; connect the Phase 5 coverage chart.
- **P8A.3 Metadata:** port CUE planning, CDDB IDs, GNUDB parsing/cache/candidate review and single/batch tag editing with previews and recoverable writes.

**Gate:** repeated scans do not create duplicates; unavailable roots do not erase library state; matching is reproducible; tag edits preserve unrelated metadata and audio content. CUE/GNUDB fixtures agree with the accepted source outputs.

### Phase 8B: playback, queue and playlists

**Depends on:** 8A and the Phase 0 backend decision. **Requirements:** F15.

- **P8B.1 Player:** managed backend lifecycle, play/pause/seek, output events and meaningful errors; preserve responsiveness during scanning.
- **P8B.2 UX/state:** mini-player, queue operations, playlists/order, shuffle/repeat, next/previous, volume and speed. Define what playback/queue state resumes after restart.
- **P8B.3 Correctness:** CUE segment seeking/end transition, gapless target from Phase 0, ReplayGain modes/headroom and output-device change handling.

**Gate:** hardware listening tests and automated timeline/queue assertions pass for the codec/CUE corpus. Analysis cannot starve playback. Package and license the selected native dependencies.

### Phase 8C: rip verification and audio defect analysis

**Depends on:** 8A and Phase 0 algorithm fixtures; independent of the playback UI. **Requirements:** F16.

- **P8C.1 Log analysis:** port supported rip-log parsers and preserve verification evidence, track association and source labels.
- **P8C.2 AccurateRip:** exact PCM decoding, offset/checksum/disc-ID logic, lookup/cache and status classification. Use known-answer fixtures for v1/v2 results and confidence.
- **P8C.3 Defect detection:** port or replace click/pop/clipping/dropout logic with documented numerical tolerances and a labelled sample corpus. The goal is to match the Dart results as closely as possible; track every unavoidable difference with evidence.
- **P8C.4 Jobs/UI:** bounded parallel analysis, persisted partial results, cancellation/resume, batch progress and distinct verified/failed/unavailable/unanalysed states.

**Gate:** checksum results match known answers exactly; heuristic changes have measured evidence; unavailable tools/network never yield a false verified result. Interrupted jobs resume safely and memory remains bounded.

## 11. Phase 9 — release hardening and platform rollout

**Depends on:** Phases 5–8 and all earlier gates. **Requirements:** all F/N requirements on the shipping platform.

### Work packages

- **P9.1 Parity audit:** walk every route/workflow in the pinned source and reconcile it with F01–F17. Record intentional differences. Close missing/error-state and keyboard workflows.
- **P9.2 Reliability:** crash recovery, large imports/libraries, slow disks, offline mode, unavailable roots, invalid credentials and concurrent long jobs. Re-run only relevant suites after fixes.
- **P9.3 Accessibility/performance:** native assistive technology, focus/text scale/contrast; publish reproducible startup/search/scroll/RSS/cancellation results against N02–N06.
- **P9.4 macOS package:** stable app/bundle identity, icons/assets/notices, entitlements, camera usage text, native library paths, Developer ID signing/notarisation/stapling and clean-machine install/update tests.
- **P9.5 Windows/Linux packages:** declared Windows architecture/toolchain/installer; Linux distribution and Wayland/X11 coverage; secret-store availability, fonts, native media/OCR dependencies and device permissions. Run the same parity matrix per OS.
- **P9.6 Documentation/release:** setup, API/server configuration, migration/rollback, backups, supported media formats, known limitations and diagnostic collection without secrets.

**Exit gate:** PRD release acceptance passes with linked evidence, reproducible artifacts and no critical unresolved data-loss/startup issue. Release macOS first under the default plan; release each additional desktop when its own gates pass. Development completion alone is not distribution readiness.

## 12. Cross-phase controls

| Risk | Early detection | Required response |
| --- | --- | --- |
| GPUI/component incompatibility | P0.2/P0.3 compile and interaction prototype | Pin one graph, isolate wrappers, document replacement controls |
| Lost migration data | P1.4 canonical fixture comparisons | Block activation and fix converter; retain source and previous Rust data |
| Divergent sync semantics | P6 protocol and two-client tests | Preserve baseline protocol; version intentional future changes separately |
| Specialised Dart audio dependency | P0.5 fixture/algorithm audit | Implement or validate equivalent algorithms; do not omit quality work from parity |
| Incorrect audio-file mutation | P8A.3 preservation/failed-write cases | Preview, verify and retain recoverable originals |
| Native permissions differ after packaging | P0.4 and P9 clean-machine tests | Re-authorisation UX and corrected manifests/identity |
| Scope drift from Flutter development | Commit-pinned inventory and periodic delta review | Choose explicit added scope; do not silently chase a moving branch |
| Provider drift | Fixture tests plus phase-specific live smoke checks | Update isolated adapters, preserve manual/offline workflows |

For each work package, record status, implementation PR/commit, acceptance evidence and known gaps. A phase exits only when its gate is satisfied; a merged PR is not sufficient evidence by itself.

## 13. First executable backlog

The next implementation session should start here:

1. Create the Phase 0 decision log and capture the source/schema/preferences inventory.
2. Resolve and pin a GPUI component stack; build the table/input/dialog prototype.
3. Measure input/focus/accessibility and table behaviour with representative data.
4. Create the all-table schema-26 fixture and a manifest of expected values/relationships.
5. Run the folder-grant, keychain, camera/OCR and audio backend spikes.
6. Finalise platform/dependency decisions and estimate the remaining work packages.
7. Begin Phase 1's persistent data foundation; do not grow the prototype into a full app before migration and transaction rules are established.

The Rust workspace and prototype now exist (Phase 0 is signed off; see its progress table). No step so far modifies the Flutter application or migrates real user data.
