# Flutter source audit and parity inventory

Inspected: 2026-12-17 at commit `10991ed209b0abf40804d31b7effdb494b87a44d`. Re-baselined 2026-12-18 to commit `456c25d7109b6e942a7149f61df3af2cb9e23705` (MyMediaScanner `main`); see §1a. Source root: `/Volumes/mac_volume_1/gitHub/MyMediaScanner`. The working tree was clean during the first inspection; the re-baseline was read from a separate clone. Target repository initially contained `.gitignore` and an Apache-2.0 `LICENSE`, with no Rust application.

This is a static source review, not a claim that the Flutter application or its tests were run. Files and tests establish implemented surfaces and intended behaviour; runtime verification belongs in Phase 0. Historical design documents are secondary to current code.

## 1. Baseline findings

- `pubspec.yaml` declares Flutter/Dart, Riverpod, GoRouter, Drift, PostgreSQL, HTTP clients, native scanning/OCR, audio playback, audio-analysis packages, CSV/PDF/printing, and platform storage integrations.
- `lib/app/router.dart` defines 17 navigation branches, including five conditional TMDB areas, plus nested edit/import/export/backup and other routes.
- `lib/data/local/database/app_database.dart` declares **schema version 27 and 19 application tables**, plus FTS infrastructure. Version 27 only adds three indexes to version 26 (§1a). The README's version 16 is stale.
- `lib/data/remote/sync/migrations/` contains migrations **001 through 008**, including join-table sync and a server transaction cursor. The README lists only 001–005.
- `lib/data/remote/sync/sync_strategy.dart` implements record-level last-write-wins with per-field conflict detection for near-simultaneous media-item edits. It is not a general per-field timestamp merge.
- `lib/presentation/screens/batch/batch_placeholder_screen.dart` contains a real batch editor despite its historical filename.
- Backup is a consistent SQLite snapshot, not a complete application bundle. Preferences and secure credentials live separately.
- Rip quality analysis depends on specialised Dart packages. Their algorithms and fixture coverage need separate porting work; changing playback libraries does not replace them.
- The source README describes restrictive project licensing while the target has Apache-2.0. Record provenance and permitted reuse of source/assets/dependencies before distribution; do not silently relabel third-party material.

## 1a. Re-baseline to `456c25d` (2026-12-18)

The 11 commits from `10991ed` to `456c25d7109b6e942a7149f61df3af2cb9e23705` were reviewed. At the new commit these facts were re-checked and still hold: 19 tables, sync migrations 001–008, 17 `StatefulShellBranch` entries in `lib/app/router.dart`, the nine-table `_allowedTables` in `postgres_sync_client.dart`, `defaultConflictThresholdMs = 60000`, backup by `VACUUM INTO`, and the database name `mymediascanner.db`.

Changes that affect the port:
- **Schema 27** (`a33e8e0`): `_createScalingIndexes` adds `idx_media_items_status` (ownership_status, deleted, date_added), `idx_rip_albums_media_item` (media_item_id) and `idx_rip_tracks_album` (rip_album_id, disc_number, track_number), both on create and on upgrade from 26. No tables or columns changed. The DDL is in `tests/fixtures/flutter-schema-27/`. Opening the populated schema-26 snapshot with the new code migrated it to a schema identical to a fresh v27 database, with every table's data unchanged.
- **Collection search** (`ddf316f`): the search field now waits 300 ms after typing pauses before re-running the collection query.
- **Rip tracks** (`776ac52`): the rips table reads tracks from one library-wide stream. `watchAllTracksByAlbum` now orders tracks by album, disc number and track number.
- **Large-library benchmark** (`7648b5a`, `benchmark/`): 20,000 media items and 2,000 rip albums (24,000 tracks) in in-memory SQLite. Medians of 5 runs on an Apple M4 Pro, 2026-12-18:
  - DAO `watchByStatus(owned)`, first emission: 28 ms.
  - The same through the repository, with JSON mapping: 115 ms.
  - `getTracksForAlbum` × 2,000: 136 ms.
  - `watchAllTracksByAlbum`, first emission: 46 ms.
  - `watchRippedMediaItemIds`, first emission: 1 ms.

  These are the Flutter reference for N03 comparisons on the same machine.
- The remaining commits change Android builds, CI and documentation only.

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

## 3a. Preference and secure-storage inventory (`456c25d`, 2026-12-18)

Outside SQLite the app stores 31 keys in `SharedPreferences` (NSUserDefaults on macOS, under bundle ID `com.paulsnow.mymediascanner`) and 22 in `FlutterSecureStorage` (the Keychain on macOS, default options). One of the secure keys is legacy. Every key is a string constant; none is built dynamically. There is no other settings store. Window geometry is saved to preferences by `WindowManagerHelper`, and the macOS security-scoped bookmark is a base64 string in preferences.

| Feature | Store | Keys (default when absent) |
| --- | --- | --- |
| Window geometry | Preferences, doubles | `window_x` and `window_y` (unset: centred); `window_width` (1200); `window_height` (800) |
| Appearance | Preferences | `theme_family` (`classic`); `theme_brightness` (`system`); `text_scale_factor` (1.0; clamped to 1.0–1.6 on write only). Legacy `theme_mode` is migrated into the first two keys, then removed |
| Layout | Preferences | `collection_view_mode` and `rip_view_mode` (`grid` or `table`, default `grid`); `master_detail_split_ratio` (0.45, not clamped); `saved_searches_v1` (a string list of JSON objects `{name, filter:{…}}`; unparseable entries are dropped) |
| Playback | Preferences | `playback_speed` (1.0, clamped to 0.5–2.0); `replay_gain_mode` (`off`/`track`/`album`, default `off`); `replay_gain_preamp_db` (0.0, clamped to ±6); `replay_gain_prevent_clipping` (true) |
| Rip library | Preferences | `rip_library_path` (unset); `rip_library_bookmark` (base64 security-scoped bookmark; renewed when stale, removed when the path is typed by hand) |
| Rip library | Secure storage | Legacy `rip_library_path`: read once, copied to preferences, and never deleted. `flac_binary_path` (`''` or unset: use `flac` from `PATH`). `click_detection_sensitivity` (`low`/`medium`/`high`, default `medium`) |
| Metadata API keys | Secure storage | `api_key_tmdb`, `api_key_discogs`, `api_key_upcitemdb`, `api_key_google_books`, `api_key_tvdb`, `api_key_fanart`, `api_key_twitch_client_id`, `api_key_twitch_client_secret`. Saving an empty value deletes the key; clearing TMDB also disables TMDB account sync |
| GnuDB | Preferences | `gnudb_username` (`mymediascanner`; saving empty stores the default) |
| Postgres connection | Secure storage, strings | `pg_host` (unset: sync not configured), `pg_port` (5432), `pg_database`, `pg_username`, `pg_password`, `pg_require_tls` and `pg_verify_certificate` (`'true'`/`'false'`, default true) |
| Postgres sync state | Preferences, ints | `sync_pull_cursor_txid` (unset: full pull); `sync_last_synced_at` (display only, ms since epoch). The latter was the pull watermark before #131, and an old value is ignored as a cursor |
| TMDB account sync settings | Preferences | `tmdb.account_sync.enabled` (false), `.enrich_scans` (true), `.two_way_sync` (true), `.mirror_ownership` (false), `.remote_first_save_enabled` (false), `.conflict_policy` (`preferLatestTimestamp`), `.last_sync_at`, `.last_sync_pulled` (0), `.last_sync_failed` (0), `.last_error` |
| TMDB account credentials | Secure storage | `tmdb.session_id` (unset: disconnected; deleted on HTTP 401), `tmdb.account_id`, `tmdb.account_username`, `tmdb.mymediascanner_list_id` |

What this means for the port:

- A new bundle ID cannot read Flutter's NSUserDefaults domain, and a sandboxed app cannot read another app's container at all. Flutter's secrets are in the data-protection keychain under its own team and bundle access group, so another app identity is expected not to read them. This is untested; see decision record 0003. Settings import should therefore be an explicit, user-driven step (for example, an export file from Flutter, or re-entry), not a silent read. Credentials need re-entry or a deliberate export; they must not be copied into plain files.
- The Rust app should keep non-secrets (`flac_binary_path`, `click_detection_sensitivity`, the Postgres host, port, database, user and TLS flags, and the TMDB account ID, username and list ID) out of the Keychain. The Flutter source already gives the reason for one of them: Keychain items don't survive relaunches of ad-hoc-signed debug builds, and then every Postgres setting disappears with `pg_host`.
- Clamp values on read as well as write.

Defects found while making the inventory (items 1–4 filed as MyMediaScanner #167–#170 on 2026-12-18):

1. **The PriceCharting token cannot be set.** `repository_providers.dart:216` and `:226` read `apiKeys['pricecharting']`, but `ApiKeysNotifier` (`settings_provider.dart:185-194`) never loads that key, and no setting or form field exists. The item-detail screen still tells users to "Add a PriceCharting token in Settings → API integrations" (`current_value_section.dart:140`).
2. **The legacy secure-storage `rip_library_path` is never deleted** after it is migrated (`rip_provider.dart:114-120`), unlike the theme migration.
3. **A Postgres configuration cannot be removed:** `PostgresConfigNotifier` only has `save`.
4. **A failed bookmark restore is silent.** When `startAccess` returns null, the stale bookmark stays stored, the user is not asked to choose the folder again (as `secure_bookmark_service.dart:32-33` advises), and `_accessRestored` blocks a retry in that session.
5. Minor:
   - After a 401 the username is kept for a "reconnect" message, but `currentState()` returns early and never reads it.
   - A cached TMDB list ID could survive a reconnect to a different account.
   - The saved window position is not checked against the connected displays.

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
