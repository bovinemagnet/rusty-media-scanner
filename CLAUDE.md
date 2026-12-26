# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

Rust/GPUI desktop port of the Flutter app **MyMediaScanner** (source at `/Volumes/mac_volume_1/gitHub/MyMediaScanner`, audited commit `456c25d7109b6e942a7149f61df3af2cb9e23705`, schema 27; the first audit was at `10991ed`, schema 26). The owner closed Phase 0 (GPUI feasibility prototype) and Phase 1 (storage) on 2026-12-19. **Phase 2 (offline collection vertical slice)** is in progress. The target is macOS on Apple Silicon first, then Windows and Linux.

**Read `STATUS.md` first when resuming work.** It is the durable progress checkpoint: current position, validation done so far, and the next steps in order. Update it after meaningful checkpoints and before ending a session.

Rusty Media Scanner is a side project: an alternative desktop implementation. Flutter remains the mobile client. Targets: macOS (current major release, Apple Silicon only), then Windows, then Linux. Audio and analysis results should match Flutter as closely as possible. Product decisions are recorded in `docs/PRD.md` §10.

Documentation policy: design, planning and decision documents are Markdown in `docs/`. User and developer documentation is Antora AsciiDoc in `src/docs`.

The planning documents are in `docs/`: `PRD.md` (requirements), `SOURCE_AUDIT.md` (Flutter baseline and compatibility constraints), `ARCHITECTURE.md` (target design) and `IMPLEMENTATION_PLAN.md` (phases, work packages and exit gates). `DATA_MODEL.md` records what every column holds (value sets, units, JSON shapes); keep enum-like stored text unchanged and apply MyMediaScanner's fallbacks only on read.

## Commands

The toolchain is pinned to Rust 1.100.1 in `rust-toolchain.toml`, with rustfmt and clippy included.

```sh
cargo check --workspace                              # fast compile check
cargo run -- --demo                                  # runs the desktop app (default member: apps/desktop) with the labelled demo
cargo run -- --data-dir /tmp/x                       # the window on a real library; it can add, edit, delete and restore items, so use a copy (an empty folder offers an import or a restore from the window; rms-storage does both too)
cargo test -p scanner-domain                         # domain unit tests (no GPUI)
cargo test -p scanner-storage                        # SQLite schema/migration tests (temp dirs; fixture only copied)
cargo run -p scanner-storage --bin rms-storage -- --data-dir /tmp/x list   # storage harness (import [--rip-library DIR] prints the import preview; import|list|search|check|add|rename|delete|backup|restore); always pass --data-dir in development
cargo test -p rusty-media-scanner --features ui-tests  # GPUI interaction tests in apps/desktop/src/app.rs
cargo test -p scanner-domain catalogue::tests::handles_empty_and_no_match_results  # single test
cargo clippy --workspace --all-targets
cargo fmt --all --check                              # formatting (CI enforces it)
cargo test -p scanner-domain --release -- --ignored --nocapture n03   # query-latency measurement (prototype baseline)
python3 tests/fixtures/flutter-schema-26-populated/verify.py   # checks the populated Flutter snapshot against its manifest
python3 tests/fixtures/flutter-schema-27/verify.py   # checks schema 27 = schema 26 + the three v27 indexes
python3 tests/fixtures/flutter-schema-27-populated/verify.py   # the MyMediaScanner-written schema-27 snapshot (manifest extends schema 26's)
python3 tests/fixtures/flutter-golden/sync/check.py   # Flutter sync merge/conflict/key-case goldens and sync_log wire format
python3 tests/fixtures/flutter-golden/cue/check.py    # dart_cue, planCueTracks and GnuDB disc ID goldens
python3 tests/fixtures/flutter-golden/audio/check.py  # AccurateRip, FLAC, rip-log and defect goldens (own AccurateRip oracle)
python3 tests/real-window/check.py                   # drives the real debug window through Kit's driver (macOS desktop session; a locked screen is fine, but one step needs an awake display)
python3 tests/performance/measure.py                 # times the real release window against PRD N02–N06 (needs a quiet computer; opens about 45 windows, one at a time; several minutes, or `--only "cancel backup"` for one job, `--only covers` for the covers)
cargo deny check                                     # licences, advisories, bans and sources (deny.toml)
gradle25w antora                                     # builds the Antora docs in src/docs to build/site (fails on warnings)
```

Gradle is used only for the documentation site. The app is built with Cargo.

CI (`.github/workflows/ci.yml`) runs clippy with `-D warnings` and both test suites on Apple Silicon macOS. The Windows and Linux GPUI jobs are non-blocking compile probes, so read their logs; the storage tests also run, blocking, on Windows and Linux (Windows checkouts may be CRLF, and file names can't contain `?`). A separate job runs `cargo deny check`. A new licence or another copyleft crate needs a decision in `docs/decisions/0001-phase-0-gpui-stack.md`, not only a `deny.toml` edit. The repository must stay on SHA-1 object IDs, because `actions/checkout` cannot fetch SHA-256 commits.

- UI tests are compiled only with `--features ui-tests`, which enables `gpui-kit/test-support`. Without the feature, `cargo test` on the desktop crate silently skips them.
- Prefer `--offline` once dependencies are fetched. In a sandbox, Cargo's network access can fail on DNS lookups. Request escalation only for downloads you actually need.
- The workspace is rustfmt-formatted with the defaults (no `rustfmt.toml`; owner, 2026-12-19). Run `cargo fmt --all` before committing; CI fails on `cargo fmt --all --check`. The `spikes/` workspaces are not covered.

## Architecture

The Cargo workspace (edition 2024, resolver 3) has three members:

- `crates/domain` (`scanner-domain`): framework-independent read models and rules. `barcode.rs` ports the Flutter normalisation and shape-based type detection rules (from `lib/core/utils/barcode_utils.dart`; it does not validate checksums). `catalogue.rs` holds `MediaSummary`, `MediaType`, `CollectionQuery` and the `query`/`selected_row` functions. **This crate must never depend on GPUI, a database driver, HTTP clients or platform SDKs.**
- `crates/storage` (`scanner-storage`): Phase 1 SQLite storage, the only crate allowed `rusqlite` (=0.43.0, bundled SQLite with FTS5). `open()` applies `migrations/` on its own `schema_migrations` ledger; Rust schema 1 is Flutter schema 27 verbatim; schema 2 replaces its two FTS update triggers with one, because SQLite fires them newest first and that damages the index (record 0004 item 18). That is the only schema difference. Rust databases carry `PRAGMA application_id` "RMS1"; `open()` refuses Flutter (id 0 with tables), foreign and newer files without writing. Flutter's `user_version` (26/27) is only for the importer. `inspect_snapshot()` reads a Flutter backup without writing (`immutable=1` URI); never open the committed fixture any other way. `import_snapshot()` builds `staging.sqlite` from a checksummed copy; Flutter's FTS triggers fill the index, so never use FTS5 `rebuild` (it would index soft-deleted rows). Bundled SQLite enables foreign keys by default and Flutter's doesn't, so connections must turn them off. A long job takes a `Cancel` and must `watch` each connection of its own (never the open library's; a backup opens a second one to compare), read files with `read_file`/`hash_file`, and end with `or_stopped`, because an interrupted check looks like a damaged file (record 0005 items 21 and 22). Every local mutation goes through `sync_log::logged_change` (the statement and its `record_change` entry in one transaction, nothing logged if no row changed); payload key order per entity is pinned to MyMediaScanner's (including its shelf-item delete `position: 0` quirk) by a byte-for-byte golden test. `Database` is the worker: one thread owns the connection; use `db.call(|conn| …)`. Start the app's storage only through `DataDir::open()` or `open_reporting()` (they recover an interrupted activation first; `has_library()` checks without creating anything); import and restore both stage into `work/` and go through `DataDir::activate`, which keeps the replaced database in `previous/`. Close (`Database::close`, or `Database::close_shared` for an `Arc` other tasks hold), don't just drop, before files move. Non-secret settings go in `DataDir::settings()` (`settings.json`, outside the database); secrets only through `scanner_domain::secrets::SecretStore`, as `Secret` values (redacted `Debug`; never log `expose()`). See `docs/decisions/0004-phase-1-storage.md`.
- `apps/desktop` (`rusty-media-scanner`): the GPUI composition root and UI.
  - `app.rs`: `CatalogueApp`, the shell view (sidebar filters, search input, table, detail panel and help dialog), plus the UI tests.
    A library item's panel details (`media_items::details`) are read in the background by `follow_selection`, which the table observer calls when the selected ID or `CollectionRows::loads()` changes, never in `render`. Kit's `overflow_y_scrollbar` wraps an element under another ID, so the panel's `detail-panel` ID sits on an outer box. A text area keeps Enter for itself.
    The app quits with its window. Quit and the close button both ask `may_close`, which waits for a backup being saved to stop; anything else that must not be cut short goes there.
  - `collection_table.rs`: `CollectionRows`, the `TableDelegate`. `request()` runs queries on the background executor using a **generation counter**, so stale results are discarded ("latest query wins"). Selection is preserved **by item ID**, not row index, across sort and filter changes.
  - `collection_grid.rs`: `CollectionGrid`, a second view over the same `TableState` (rows, query and selection live only there). Its columns depend on the space, so it builds its list inside a `canvas` prepaint.
  - `covers.rs`: `Covers`, the covers of the items on screen, for the grid and the detail panel. It is the app's only network access, and it is off until the user turns it on (`show_covers`; owner, 2026-12-23). Each viewer calls `want` with what it shows, and `get` when it draws; never pass a stored address to GPUI's `img`, which would fetch it by itself, whole and without these rules. HTTPS and public addresses only, at each redirect; never log an address. The network is a `Fetch` function: in tests it panics unless the test answers with `answer_with`. Limits and reasons are in record 0005 item 23.
  - `item_form.rs`: `ItemForm`, the form for adding by hand and editing (its rules are in `scanner_domain::item_form`). It saves through `media_items::edit`, which writes only the fields that differ, so compare with the item as it was read and never save from a `MediaSummary`. Kit's `Textarea` takes no `.id()`; tests find it as `("input", entity_id)`. Focus-driven scrolling in a dialog happens between updates, so assert it in a later `turn`.
  - `scan.rs`: `Scan`, the Scan screen, in the collection's place (`CatalogueApp::is_scanning`; only an open library has it). A USB scanner is a keyboard that ends with Enter, so the field must have the focus after every answer (`results_focus` returns it while scanning), and Enter saves no form opened there. While it is shown it looks again when `CollectionRows::loads()` changes. What is the same barcode is decided only by `scanner_domain::barcode::is_same`. Never log a barcode. See record 0006.
  - `import.rs`: importing a MyMediaScanner backup and restoring one of our own, one flow with a `Kind` (the dialog's IDs are `import-*` for both): `read` (blocking, into `work/import-<ms>` or `work/restore-<ms>`; anything but success leaves nothing) and the preview's and refusals' words. The dialog and its steps (`Import`, `Step`) are driven from `app.rs`. The swap is `CollectionRows::replace_library`: it swaps with `DataDir::swap_in` (`activate`, settled at once if interrupted), takes the database first, blocks `load` while `replacing`, and retries `close_shared` on a timer, because blocking the executor would starve the task it waits for (tests must `advance_clock`). File panels go through `choose_file`; `check.py` answers it with `RUSTY_MEDIA_OPEN_FILE` in `driver` builds (`choose_new_file` and `RUSTY_MEDIA_SAVE_FILE` for the save panel).
  - `backup.rs`: saving a backup: its steps (`Backup`), the suggested name and why one failed. The Backup & restore dialog is `open_backup` in `app.rs`; it stays until a cancelled backup has really stopped, because the library's thread is busy until then; `backup_to` never replaces a file.
  - `logging.rs`: the log (standard error, plus `DIR/logs/` for a library), through `tracing`. Log where a result is handled in the app, never in the storage or domain crates. Log item IDs and counts, never titles, search text or an error's `{e}`: use `StorageError::for_log` (and `ImportError`'s and `SnapshotError`'s), and don't use GPUI's `log_err`/`detach_and_log_err` on a storage result. UI tests read it with `logging::tests::capture()`.
  - `measure.rs`: a child module of `app.rs`, only with the `measure` feature: it drives the window for `tests/performance/measure.py` and prints raw times (`RUSTY_MEDIA_MEASURE=launch|scroll table PX|scroll grid PX|search|cancel import|restore|backup POINTS`, always with `--data-dir`; `covers` makes the covers for the others, without a window; `crates/storage/examples/make_library.rs` makes the libraries). A measuring run reads made-up covers in place of the network (record 0005 item 24). Kit's driver doesn't work in release builds. The rules for adding a search debounce or paging are in record 0005 item 19; measure before changing the query or drawing path.
  - `remembered.rs`: `Remembered`, what the window keeps between launches (place, size, view, text size, theme, the detail panel's width, whether covers are shown) in `DataDir::settings()`. `load` reads it before the window opens (`window_options`); a change goes through `keep_*`, which saves in the background half a second later, or at quit (`save_now`, on the UI thread, because GPUI stops waiting for tasks 200 ms after a quit), and only once a library is open (never the demo, the welcome screen or a refused library or settings file). Each save re-reads the file and changes only its own keys, so add a setting as a field of `Changes`. `collection_view_mode` stays `None` until a view is chosen. `master_detail_split_ratio` isn't used (item 25). On macOS save `viewport_size`, not the bounds' size: a window is opened by its size without the title bar. See record 0005 items 20 and 25.
  - `icons.rs`: `AppAssets`. Kit bundles only about 100 icons; any other `assets::IconName` compiles but draws as nothing, so list it in `icon_assets!`.
  - `demo.rs`: a synthetic data generator. Demo data must stay visibly labelled and must never mix with real user data.
  - `collection_table::Source` is `Demo { count }` (`--demo`) or `Library(path)` (`--data-dir DIR`, or with no argument the default folder from `default_data_dir()`). A plain `cargo run` opens your real default library, so in development pass `--demo` or `--data-dir`, and tests never launch without one (`check.py` points `HOME` at a temporary folder for its first-run check). A folder without a library shows the welcome screen (`first_run`) and creates nothing until "Start an empty library" or a confirmed import; the log file attaches then (`logging::attach`). A refused open shows `Failure` (a heading and what to do, `open_failure`), never demo rows, and changes nothing; a recovered activation shows `notice`. A library loads once in the background (`CollectionRows::load`: `DataDir::open`, then `media_items::summaries`, the owned live items: the wishlist is left out, as in MyMediaScanner), and queries run in memory. Library mode hides every demo label and control, and a failed open shows the error, never demo rows. Table columns are looked up through the delegate's `columns` (on-screen order), never a fixed index; the default sort is Added, newest first. A library searches its FTS5 index from two characters (`media_items::search_ids`, ranked; `catalogue::ranked`), as MyMediaScanner does; the demo keeps its in-memory word search. "More filters" sets `CollectionQuery.facets`, which `query` and `ranked` both apply. Sort from outside the table only through `CollectionRows::sort_by`: Kit caches the header arrows, so the columns must be rebuilt, at their current widths. Changes go through `CollectionRows::change` (the write on the background executor, then a reload that keeps the list's place); a failure goes in `write_failure`. Kit's dialogs take Enter whatever has the focus, so put a dialog's buttons in the `DIALOG_BUTTONS` key context. See `docs/decisions/0005-phase-2-collection.md`.

`spikes/` holds throwaway Phase 0 spike packages (audio, Vision OCR, keychain, folder grant and camera). Each is its own Cargo workspace, outside the app's graph, lints and `deny.toml`; build them from their own directories. Results are in `docs/decisions/0003-phase-0-native-spikes.md`.

`ARCHITECTURE.md` §2 plans more crates: `integrations`, `media`, `platform` and `ui`. Create each one only when its owning phase starts; don't scaffold empty crates. Compile-time dependencies point inward to domain port traits.

### GPUI specifics

- GPUI comes **only** through `gpui-kit` 1.0.0 (pinned with `=`), which re-exports it as `gpui_kit::*` and the components as `gpui_kit::component::*`. The resolved core is upstream `gpui` 0.3.0. Never add a second, separate `gpui` dependency.
- Use the pinned crate sources as the API reference, not web examples, which are often for older versions: `~/.cargo/registry/src/index.crates.io-*/gpui-kit-1.0.0/` and `gpui-component-1.0.0/`. In particular, Kit's `examples/data_table_workflows.rs` covers table delegates, retained inputs and selection, and `tests/ui.rs` shows the interaction test API (`window.find(id)`, `click`, `input`, `press`, `render_frame`, `cx.run_until_parked()`).
- gpui 0.3.0 gotchas, recorded in `docs/decisions/0001-phase-0-gpui-stack.md`:
  - `secondary-` shortcuts need `KeyBinding::load`, because `KeyBinding::new` panics on them.
  - Shortcuts only fire when focus is inside their key context, so the shell view focuses its own handle at startup.
  - Call `render_frame` before asserting with `window.find(...)`.
- UI tests locate elements by element ID (for example `"search"`, `"collection-status"`, `"detail-title"`), so keep those IDs stable.
- Never do I/O, database queries or heavy computation in `render`. Keep input entities alive across renders and subscribe to them once.

## Working rules for this repo

- **TDD is required**: red → green → refactor for new behaviour. For UI behaviour, write a failing `#[gpui_kit::test]` first.
- `unsafe_code` is forbidden workspace-wide, and `clippy::all` warns.
- **Never open the Flutter app's database or source for writes.** The migration plan imports a snapshot copy into a separate data directory.
- Don't claim persistence, import compatibility, parity or phase completion based on a demo window. Phase exits require the evidence listed in `IMPLEMENTATION_PLAN.md`.
- Work goes on a branch with a PR (GitHub stacks are fine). Never reset or clean the working tree.
