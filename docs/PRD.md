# Product requirements: Rusty Media Scanner

Date: 2026-12-17  
Status: proposed implementation baseline  
Source: MyMediaScanner at `456c25d7109b6e942a7149f61df3af2cb9e23705` (re-baselined from `10991ed` on 2026-12-18)  
Related: [source audit](SOURCE_AUDIT.md), [architecture](ARCHITECTURE.md), [delivery plan](IMPLEMENTATION_PLAN.md).

## 1. Product objective

Port MyMediaScanner's desktop experience to Rust and GPUI while preserving the user's catalogue, workflow semantics, and interoperability with the existing Flutter application. The result should feel like a responsive desktop application, work offline, and remain usable during large scans, metadata lookups, synchronisation, and audio analysis.

This is a side project. It provides an **alternative desktop implementation** and does not replace the Flutter application. Flutter remains the mobile client and stays available on desktop, which makes interoperability through the existing sync protocol a core requirement.

This is a behavioural port with a rebuilt interface. Dart widgets, Riverpod providers, Flutter plugins, and generated Drift code are replaced. Domain rules, data formats, fixtures, interaction conventions, and suitable assets inform the Rust implementation.

## 2. Users and jobs

| User | Primary job | Success condition |
| --- | --- | --- |
| Physical media collector | Scan CDs, films, TV releases, books, and games into a catalogue | Correct edition chosen, duplicates identified, item saved even when metadata is unavailable |
| Collection organiser | Find, rate, review, shelve, locate, and track consumption of media | Changes persist immediately and search reflects them |
| Lender | Record borrowers, loans, returns, and due dates | Active loans and overdue items remain visible and recoverable |
| Music collector | Match a local rip library to physical albums and listen to it | Accurate coverage, usable playback, trustworthy quality results |
| Existing MyMediaScanner user | Move to Rust without rebuilding a collection | Verified migration and continued optional sync with Flutter clients |

## 3. Platform and release scope

**Decided (2026-12-17):** macOS first, then Windows, then Linux, all using the same core and GPUI interface. Flutter remains the mobile client. On macOS, support the current major release only, on Apple Silicon (arm64) only; Intel Macs are out of scope. Keep platform-specific code behind adapters from the first phase. Windows and Linux version and architecture support is decided before their own Phase 9 releases.

GPUI currently documents desktop and browser support and experimental iOS support. That is not evidence that this application's camera, audio, storage, and sync stack is ready for mobile. Mobile replacement and browser delivery require separate feasibility work. See the [upstream GPUI README](https://github.com/zed-industries/gpui/blob/main/README.md).

| Milestone | Product promise | Completion gate |
| --- | --- | --- |
| Feasibility | GPUI and native integrations can support the product | Phase 0 evidence and dependency decision recorded |
| Catalogue alpha | Useful offline macOS catalogue and reliable migration | Phases 1–3; manual/USB entry, metadata lookup, collection editing, search, backup |
| Desktop beta | Existing major desktop workflows are available | Phases 4–8; organisation, imports/exports, sync, camera/OCR, rips, playback, quality |
| macOS 1.0 | Validated desktop parity on the first platform | Phase 9 release gates; no unresolved data-loss defects |
| Windows/Linux releases | Same requirements on each declared supported platform | Platform-specific Phase 9 matrix passes independently |

Early releases must explicitly identify incomplete features. A catalogue alpha is not the full Flutter replacement.

### Non-goals for this port

- Replacing Android/iOS in the initial desktop release.
- Introducing a hosted account service or replacing the self-hosted PostgreSQL protocol.
- Redesigning the product's metadata model or sync conflict policy during the compatibility port.
- Optical-disc extraction, video playback, a streaming service, or new metadata providers beyond the existing source scope.
- Reproducing Flutter widget internals or animations pixel for pixel.
- Adding telemetry, advertising, or mandatory network connectivity.

## 4. Required workflows

1. **Migrate and browse:** select a Flutter backup, inspect the migration report, import into separate Rust storage, verify counts and relationships, browse/search, edit an item, restart, and confirm persistence.
2. **Scan and save:** receive a barcode from USB/manual entry or camera; choose media type; obtain candidates; inspect metadata and ownership target; resolve duplicates; save locally or use the explicitly selected TMDB mode.
3. **Batch acquisition:** collect a queue, review unresolved entries, undo/redo review changes, save selected records, and reopen session history after restart.
4. **Organise and lend:** add tags and ordered shelves, assign locations/series, record progress and ratings, lend to a borrower, and record return.
5. **Sync across applications:** edit in Rust and Flutter against a test PostgreSQL server, exchange changes, surface conflicts, restart with an unresolved conflict, resolve, and converge.
6. **Manage music:** grant folder access, scan a library, inspect album/track/artwork data, match physical items, play tracks or CUE segments, edit tags safely, and run cancellable verification.
7. **Recover:** export a consistent backup, reject a corrupt or unsupported backup, restore on restart, and retain a rollback copy.

## 5. Functional requirements and acceptance

All requirements below belong to full desktop parity. The phase column defines delivery order, not permission to omit later features.

| ID | Requirement | Observable acceptance | Phase |
| --- | --- | --- | --- |
| F01 | Offline local collection for film, TV, music, book, game, and unknown types | Create/edit/read/delete/restore records offline; preserve IDs, metadata, ratings, reviews, ownership, condition, purchase/value and progress fields | 2 |
| F02 | Collection table/grid and item detail | Search with FTS5, combine facets, sort, select by keyboard, resize master/detail, preserve view state, and navigate large libraries without loading every cover | 2 |
| F03 | Safe Flutter migration and backup | Import a schema-26 or schema-27 snapshot with a report; all supported records and relationships preserved; source unchanged; failed import never activates partial state | 1–2 |
| F04 | Manual and USB barcode scanning | Preserve leading zeroes, validate supported formats, handle repeat scans and scanner terminators, and keep scanning from corrupting ordinary text entry | 3 |
| F05 | Metadata lookup and confirmation | Candidate selection, title search, fallback, provenance, cache, missing-cover recovery, no-result/manual-save path, and actionable provider failures | 3, 5 |
| F06 | Batch scanning/editor/history | Duplicate detection against collection and queue; undo/redo; restart-safe queue; partial save reports exactly which items succeeded | 3 |
| F07 | Organisation and personal tracking | Tags, ordered shelves, locations, series, wishlist-to-owned conversion, ratings/reviews and consumption progress persist; duplicate and trash tools preserve relationships | 4 |
| F08 | Lending | Borrowers, due dates, returns/history, overdue display and permission-aware notifications work across restart | 4 |
| F09 | Dashboard and discovery | Collection summaries, random pick, recommendations, wishlist suggestions and saved searches behave consistently with source fixtures | 4–5 |
| F10 | Interchange and reporting | Existing import formats have previews, mapping/errors and duplicate handling; CSV/JSON export, insights, static HTML export and printable PDF labels retain intended data | 4–5 |
| F11 | PostgreSQL sync | Rust/Flutter push/pull converge for the existing nine replicated tables; deletes and join-table edits propagate; conflicts survive restart; interrupted pulls do not skip records | 6 |
| F12 | TMDB account workflows | Connect/disconnect, import, lists, watchlist/rated/favourites/saved buckets, local/remote-first saves, ownership mirroring, conflicts and pending retries preserve intent | 6 |
| F13 | Desktop camera and cover OCR | Permission/device failures have recovery; camera and file-based recognition support confirmation; low-confidence text does not silently become accepted metadata | 7 |
| F14 | Rip library and metadata editing | Incremental/rescannable albums/tracks, artwork, collection coverage, matching, CUE, GNUDB candidate selection and safe individual/batch tag edits work on fixtures and actual files | 8A |
| F15 | Audio playback | Queue, playlists, play/pause, seek, next/previous, volume, shuffle, repeat, speed and ReplayGain work; CUE segment boundaries and missing-file errors are correct | 8B |
| F16 | Quality analysis | Rip-log results, AccurateRip checks and defect detection distinguish verified, failed, unavailable and unanalysed states; cancellation and resume do not imply false success | 8C |
| F17 | Settings and platform integration | Theme/text scale, paths, folder grants, secure credentials, notifications, external URLs, authentication return flow and About information work on each shipping OS | 1–9 |

Provider scope includes TMDB, TVDB, MusicBrainz, Cover Art Archive, Discogs, Google Books, Open Library, UPCitemdb, IGDB/Twitch authentication, TheAudioDB, fanart.tv, existing valuation sources, and GNUDB. Match source routing and settings; configure integrations only when required credentials exist. Live provider policy and availability must be rechecked during implementation.

## 6. Interface requirements

- GPUI owns the application window and interface. Evaluate GPUI Kit's component layer for standard controls; application-owned components cover collection cards, scanner confirmation, rip health and playback.
- Retain recognisable navigation: dashboard, collection, scan, shelves, batch, insights, settings, rips, wishlist, locations, series, suggestions, and conditional TMDB sections. Borrowers, import/export, labels, backup, trash and dedupe remain discoverable from relevant areas.
- Support keyboard-first operation, visible focus, platform shortcut conventions, native menus and clipboard, contextual actions, and focus restoration after dialogs.
- Support light/dark themes and text scaling. Audit current theme-family preferences and assets; retain existing families unless a documented design decision replaces them.
- Provide distinct empty, loading, offline, permission-denied, retryable-error and partial-result states. Long tasks expose progress and cancellation.
- Keep editing responsive while metadata, scanning, sync and audio work run. A stale lookup must not overwrite a newer user selection.
- Validate screen-reader roles, labels, focus, tables and dialogs with VoiceOver first, then Narrator and Orca for their platform releases. UI framework support alone is not an accessibility acceptance test.

## 7. Non-functional requirements

These are proposed measurement targets, not claims about existing performance. Phase 0 records reference hardware and baseline methodology; later changes to budgets require a documented reason.

| ID | Target | Validation |
| --- | --- | --- |
| N01 | No loss of supported user data during migration, crash recovery or backup | Count/field/relationship comparisons, integrity checks and injected failures |
| N02 | Usable first collection view within 2 seconds in a release build with 10,000 items | 20 cold launches on reference hardware; report median/p95 and cache state |
| N03 | Local search/filter results p95 within 150 ms, excluding deliberate input debounce | Fixed queries over 10,000 items and a 100,000-item stress set; record stress results separately |
| N04 | Scrolling meets a 60 Hz frame budget for at least 95% of sampled frames | Ten-second table/grid traces with cached and missing covers; no synchronous I/O in render |
| N05 | UI memory bounded by visible rows, bounded caches and job concurrency | Target under 400 MiB steady RSS with 10,000 items; track peak during scanning separately |
| N06 | Long-job cancellation acknowledged within 1 second | Worker interruption at documented safe boundaries; interrupted work reports partial state |
| N07 | Full offline catalogue, organisation, local playback and backup | Exercise workflows with network disabled; online-only actions clearly unavailable |
| N08 | Credentials stay in OS secure storage and out of ordinary exports/logs | Redaction tests, export inspection, keychain failure exercise; TLS verification enabled by default |
| N09 | Reproducible supported builds | Pinned toolchain/dependencies, locked CI builds, documented native dependencies and license inventory |

## 8. Data compatibility and migration policy

Use a **copy/import migration**, never share a writable SQLite file between the Flutter and Rust applications. Preserve source IDs and timestamps. Keep original snapshots and a reversible activation procedure. SQLite schema versions 26 and 27 are the required import baselines (27 only adds indexes); older versions need explicit fixtures and an approved non-destructive conversion path. Unknown newer versions are rejected with an explanation.

Database backup does not imply migration of preferences, keychain credentials, artwork caches, security-scoped bookmarks, or media files. Report these separately. Re-authentication and folder re-selection are valid, visible migration steps. Preserve pending sync/TMDB intent but keep outbound integrations paused until accounts and server configuration are verified.

Flutter mobile continues using its own local database. Interoperability is through the existing PostgreSQL protocol for supported entities. Local rip state, playlists and device-specific state do not become shared automatically.

## 9. Release acceptance

- Every F requirement has an automated test, a documented manual acceptance procedure, or both; evidence is linked from the delivery checklist.
- A representative Flutter snapshot migrates without unexplained differences; original files are unchanged.
- No known critical data-loss, credential-exposure or startup-blocking defect remains.
- Sync compatibility is exercised with the pinned Flutter baseline and the chosen server migration level.
- Real USB input, camera/OCR, audio output, keychain access, folder access and restart recovery pass on the shipping OS.
- Installer, signing/notarisation where applicable, fresh install, upgrade, uninstall/data retention and rollback are tested.
- No absolute claim of parity is made for an untested platform or an unfinished audio/provider feature.

## 10. Decisions still to confirm

| Decision | Default or outcome | Status |
| --- | --- | --- |
| Platform order | macOS, then Windows, then Linux; Flutter retained for mobile; Rust is an alternative desktop implementation | **Decided** 2026-12-17 |
| Branding/application identity | Display name **Rusty Media Scanner**; bundle ID `com.paulsnow.rustymediascanner`, distinct from Flutter's `com.paulsnow.mymediascanner` | Name decided 2026-12-17; bundle ID confirmed 2026-12-18 |
| OS/CPU support | macOS: current major release, Apple Silicon only. Windows/Linux matrix decided before their releases | macOS **decided** 2026-12-17 |
| Old database support | Schemas 26 and 27 required; earlier versions explicit, fixture-driven additions | Phase 1 |
| Component dependency | Evaluate GPUI Kit with its matched GPUI dependency graph | Phase 0 |
| Audio strategy | Match Flutter's behaviour and results as closely as possible (codecs, CUE, ReplayGain, AccurateRip, defect detection), and record every unavoidable difference. The backend choice compares Rust and native-library options against that goal | Goal **decided** 2026-12-17; backend by 8B |
| Documentation | Design, planning and decision documents stay Markdown in `docs/`. User and developer documentation is Antora AsciiDoc in `src/docs` | **Decided** 2026-12-17 |
| Reference hardware | Apple M4 Pro, macOS 27.2.1 (the development Mac) for the N02–N06 measurements | Confirmed 2026-12-18 |
| Launch and data screens (P2.4) | A plain launch opens the default library; a first run offers import from MyMediaScanner, restore a backup or start empty, and creates nothing until one is chosen. The demo moves behind `--demo`. A restore or an import is swapped in at once (journalled; the old library kept in `previous/`), not at the next start as in MyMediaScanner. Settings in P2.4 are messages and a Backup & restore dialog only; a settings screen comes with the settings that need one | **Decided** 2026-12-22 |
| Online lookups (Phase 3) | Off until the user turns them on, with one switch for all services. Requests name the app and its version only, without a contact | **Decided** 2026-12-26 |
| UPCitemdb without a key | Stays for now, on its trial plan. Decide again before a release | **Decided** 2026-12-26 |
| Services that need keys | The keys' storage and settings screen, TMDB, Discogs and Google Books move from Phase 3 to Phase 5 (P5.1). Their terms are read and decided there (record 0006, questions 7, 9 and 10) | **Decided** 2026-12-26 |
| Release timing | Estimate after feasibility and fixture audit; no unsupported calendar commitment | Phase 0 |

Open items keep their defaults until they are decided. Scope changes should update this PRD, the parity inventory, and the affected phase gates together.
