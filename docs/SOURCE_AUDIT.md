# Flutter source audit and parity inventory

Inspected: 2026-12-17. Source root: `/Volumes/mac_volume_1/gitHub/MyMediaScanner`. Commit: `10991ed209b0abf40804d31b7effdb494b87a44d`; working tree was clean during inspection. Target repository initially contained `.gitignore` and an Apache-2.0 `LICENSE`, with no Rust application.

This is a static source review, not a claim that the Flutter application or its tests were run. Files and tests establish implemented surfaces and intended behaviour; runtime verification belongs in Phase 0. Historical design documents are secondary to current code.

## 1. Baseline findings

- `pubspec.yaml` declares Flutter/Dart, Riverpod, GoRouter, Drift, PostgreSQL, HTTP clients, native scanning/OCR, audio playback, audio-analysis packages, CSV/PDF/printing, and platform storage integrations.
- `lib/app/router.dart` defines 17 navigation branches, including five conditional TMDB areas, plus nested edit/import/export/backup and other routes.
- `lib/data/local/database/app_database.dart` declares **schema version 26 and 19 application tables**, plus FTS infrastructure. The README's version 16 is stale.
- `lib/data/remote/sync/migrations/` contains migrations **001 through 008**, including join-table sync and a server transaction cursor. The README lists only 001–005.
- `lib/data/remote/sync/sync_strategy.dart` implements record-level last-write-wins with per-field conflict detection for near-simultaneous media-item edits. It is not a general per-field timestamp merge.
- `lib/presentation/screens/batch/batch_placeholder_screen.dart` contains a real batch editor despite its historical filename.
- Backup is a consistent SQLite snapshot, not a complete application bundle. Preferences and secure credentials live separately.
- Rip quality analysis depends on specialised Dart packages. Their algorithms and fixture coverage need separate porting work; changing playback libraries does not replace them.
- The source README describes restrictive project licensing while the target has Apache-2.0. Record provenance and permitted reuse of source/assets/dependencies before distribution; do not silently relabel third-party material.

## 2. Feature-to-source map

Paths below are relative to the source root. The phase assignments correspond to the [implementation plan](IMPLEMENTATION_PLAN.md).

| Feature | Implementation evidence | Existing regression evidence / port focus | Phase |
| --- | --- | --- | --- |
| App shell/themes/navigation | `lib/app/router.dart`, `lib/app/theme/`, `lib/presentation/widgets/app_scaffold.dart` | `integration_test/navigation_test.dart`, keyboard/navigation widget tests | 0–2 |
| Collection and details | `lib/presentation/screens/collection/`, `lib/presentation/screens/item_detail/`, `lib/domain/entities/media_item.dart` | `integration_test/collection_flow_test.dart`, `item_detail_test.dart`; FTS/DAO tests | 2 |
| Scanning/confirmation/disambiguation | `lib/core/services/camera/`, `lib/domain/usecases/scan_barcode_usecase.dart`, scanner/metadata-confirm/disambiguation screens | Barcode utilities, duplicate and candidate widget tests | 3, 7 |
| Metadata providers | `lib/data/repositories/metadata_repository_impl.dart`, `lib/data/remote/api/`, `lib/data/mappers/` | Provider mapper tests and metadata repository tests | 3, 5 |
| Batch editor | `lib/presentation/providers/batch_editor_provider.dart`, batch screens and queue tables | `integration_test/batch_editor_test.dart`, batch history tests | 3 |
| Tags/shelves/wishlist | Domain repositories/use cases, corresponding screens/providers | `integration_test/tags_test.dart`, `shelf_crud_test.dart`, wishlist tests | 4 |
| Borrowers/loans | `lib/domain/usecases/lend_item_usecase.dart`, `return_item_usecase.dart`, borrowers screens | `integration_test/lending_test.dart`, loans DAO tests | 4 |
| Locations/series/progress | Locations/series tables, `resolve_series_usecase.dart`, `update_progress_usecase.dart` | Location/series DAO tests, progress and series use-case tests | 4 |
| Recommendations/value/suggestions | `recommend_next_usecase.dart`, `wishlist_suggestions_usecase.dart`, `lookup_current_value_usecase.dart`, scoring services | Scorer/profile/value tests | 5 |
| Imports/exports/labels/insights | `lib/data/importers/`, `export_collection_usecase.dart`, `lib/domain/services/static_export_service.dart`, `label_pdf_generator.dart`, statistics screen | Import parser/export/report tests, `integration_test/insights_test.dart` | 4–5 |
| Backup/trash/dedupe | `lib/data/services/backup_service.dart`, `database_location.dart`, settings screens | Backup tests, migration recovery, trash and delete tests | 1–4 |
| PostgreSQL sync | `lib/data/repositories/sync_repository_impl.dart`, `lib/data/remote/sync/` | Cursor, joins, conflicts, invalid payload, server-column and live PostgreSQL tests | 6 |
| TMDB account integration | `tmdb_account_sync_repository_impl.dart`, TMDB use cases, bridge table, settings and TMDB screens | `integration_test/tmdb_account_sync_test.dart`, account repository/use-case tests | 6 |
| Rip scanning/artwork/matching | `scan_rip_library_usecase.dart`, `match_rips_usecase.dart`, rip DAO/screens, `rip_cover_extractor.dart` | Rip scanner/coverage/matching/artwork tests and integration tests | 8A |
| CUE/GNUDB/tag editing | `lib/domain/services/cue_track_planner.dart`, `lib/core/gnudb/`, edit/apply/lookup use cases, FLAC utilities | CUE/CDDB offsets, GNUDB response/mapper, tag-edit tests | 8A–8B |
| Playback/queue/playlists | `lib/core/services/audio/`, audio/queue/playlist providers, mini-player | `integration_test/playlist_test.dart`, mini-player and ReplayGain tests | 8B |
| Audio analysis | `lib/domain/usecases/analyse_rip_quality_usecase.dart`, decoders, rip entities | `test/helpers/flac_fixtures.dart`, analysis/health/decoder tests | 8C |
| Native integrations | `macos/Runner/MainFlutterWindow.swift`, `secure_bookmark_service.dart`, OCR utilities, notification service | Bookmark/provider and OCR tests, platform release configuration tests | 0, 7, 9 |

The full source test tree is an input to a portable fixture corpus. Generated `.freezed.dart`/`.g.dart` files and widget snapshots are not source code to translate mechanically. Expected outcomes should be retained where they describe intended behaviour; apparent defects should become explicit decisions.

## 3. Database inventory

| Classification | Tables | Migration treatment |
| --- | --- | --- |
| Replicated user records | `media_items`, `tags`, `shelves`, `borrowers`, `loans`, `locations`, `series` | Preserve IDs, timestamps, soft deletes and fields |
| Replicated relationships | `media_item_tags`, `shelf_items` | Preserve composite identity, ordering and deletion semantics |
| Local music data | `rip_albums`, `rip_tracks`, `playlists`, `playlist_tracks` | Preserve links/results/ordering; validate paths separately |
| Local batch data | `batch_sessions`, `batch_queue_items` | Preserve resumable review state |
| Local integration state | `barcode_cache`, `sync_log`, `tmdb_account_sync_items`, `sync_conflicts` | Preserve pending intent/conflicts; validate account/server association before resuming |
| Derived search structures | FTS table, triggers and indexes | Rebuild/verify against live non-deleted items |

Table definitions live in `lib/data/local/database/tables/`; physical SQL names must be verified against generated schema or a fixture database. Do not infer storage encoding from Rust field names.

Media-item fields include barcode/type, category/title, descriptive metadata, cover URL, year/publisher/format, JSON genres/extra metadata/provenance, personal and critic ratings, ownership/condition/purchase data, current value/date, location/series/progress, timestamps and deletion state.

`AppConstants.databaseName` is `mymediascanner.db`; `DatabaseLocation.fileName` appends `.sqlite`, producing `mymediascanner.db.sqlite` in the application documents directory. Discover/import through a user-selected snapshot instead of assuming a universal absolute path.

## 4. Compatibility details that must survive the port

1. SQLite migration history includes recovery paths and a destructive rip-table rebuild before version 17. Do not replay that migration blindly on the only copy of a user's data.
2. FTS has regression tests for soft deletion and hard deletion of unindexed records. Search results must never resurrect trash.
3. PostgreSQL serialisation distinguishes local camelCase, wire snake_case, composite relationship keys and server-owned columns. Preserve the nine-table allow-list.
4. Sync pull uses a server transaction-ID cursor and horizon, with an inclusive overlap. A client wall clock is not a replacement. Conflicts persist before cursor advancement and block unsafe pushes.
5. Automatic media-item merge selects the newer whole record; local wins a tie. Default conflict detection window is 60,000 ms. Other replicated entities have different conflict behaviour; reproduce it from tests.
6. `tmdb_account_sync_items` is intentionally device-local and is not PostgreSQL-replicated. Remote-first entries may have no local media-item ID.
7. `BackupService` uses `VACUUM INTO`; restore is staged until restart and retains a previous database. Copying a live main SQLite file alone can omit committed WAL data.
8. macOS library access may depend on security-scoped bookmarks. A new bundle/signing identity may need a new folder grant. Keychain credentials likewise cannot be assumed portable.
9. Rip-log verification, AccurateRip calculations, PCM decoding, defect detection, CUE offsets and ReplayGain are distinct responsibilities with different correctness criteria.

## 5. GPUI research baseline

Checked 2026-12-17; upstream pages can change. Record exact dependency revisions during Phase 0.

| Source | Finding relevant to this plan |
| --- | --- |
| [GPUI upstream README](https://github.com/zed-industries/gpui/blob/main/README.md) | Standalone upstream repository; pre-1.0 API changes; desktop platform support; experimental iOS; matching GPUI/platform crates |
| [GPUI documentation](https://gpui.rs/docs/) | Reference for entities, views, actions, async work and testing |
| [GPUI homepage](https://gpui.rs/) | Documents native platform integration and AccessKit accessibility; verify those paths in this app |
| [Former GPUI Component documentation](https://longbridge.github.io/gpui-component/) | Redirects to GPUI Kit |
| [GPUI Kit](https://gpui-kit.com/) | Component library candidate for inputs, tables, lists, themes and charts |
| [GPUI Kit getting started](https://gpui-kit.com/docs/getting-started/) | Shows Kit 1.0.0 using matched upstream snapshot dependencies and re-exports; mixing independently selected GPUI types can break compatibility |

The planning recommendation is to prototype the component stack as a single resolved dependency graph. Do not combine an old Zed Git pin, current standalone GPUI and arbitrary component versions based only on their names.
