# 0005: Phase 2 offline collection

Status: **proposed**. Date: 2026-12-19. Author: Paul Snow.

## Context

Phase 2 (P2.1–P2.5 in the [implementation plan](../IMPLEMENTATION_PLAN.md)) turns the Phase 0 prototype window into an offline collection that works on a real imported library. The owner closed Phase 1 and started Phase 2 on 2026-12-19. Phase 0 still waits for the owner's unplug and VoiceOver checks.

The storage layer from Phase 1 ([record 0004](0004-phase-1-storage.md)) can import, read, change, back up and restore a library. Until this record, only the `rms-storage` harness used it, and the window showed synthetic demo data only.

## Decisions

1. **First slice: the window reads a real library, read-only (P2.2).**
   - `--data-dir DIR` shows the library in that folder. Without it, the window shows the labelled demo, exactly as before.
   - There is no default data folder yet: a plain `cargo run` never creates or opens a real library. `default_data_dir()` is used once onboarding (P2.4) can explain what is being created.
   - A folder with no library gets a new, empty one (`DataDir::open`), shown as "This library has no items yet."
2. **Demo data and a library are never mixed.**
   - The source is an enum in the desktop crate, `collection_table::Source`: `Demo { count }` or `Library(path)`.
   - In library mode:
     - the demo label, the stress toggle, the add-item button and the demo artwork are absent, and the footer says "Your library · Read-only for now";
     - a library that can't be opened shows the storage error's message (`library-error`, an alert) and the status "Library unavailable", never demo rows.
   - No port trait yet: there is one consumer and one implementation. A domain port arrives when a second source or test double needs it (owner, 2026-12-19: port traits with their features).
3. **The library loads once, in the background, and queries run in memory.**
   - `CollectionRows::load` opens the data folder (`DataDir::open`, which also recovers an interrupted activation) and reads `media_items::summaries` on the background executor. `Database::call` blocks, so it never runs on the main thread or in `render`.
   - Queries keep the Phase 0 `catalogue::query` and its generation counter (the latest query wins). Loads have their own generation, so the latest load wins too.
   - `items` and `rows` change together, when a query finishes. The loaded items wait in a separate field, so a render between a load and its query never pairs old rows with new items. The stress-toggle test found this.
   - In-memory search is not FTS5 search: the search box matches title, creator and barcode like the demo. FTS5, paging and MyMediaScanner's search parity are P2.2 work, not claimed here.
4. **What a row shows.** `media_items::summaries` returns `MediaSummary` for owned live rows (`deleted = 0` and not on the wishlist):
   - **the wishlist is not in the collection**, as in MyMediaScanner (`collection_provider.dart`). Only the exact text `wishlist` is left out: an unknown ownership status reads as owned (`DATA_MODEL.md`). MyMediaScanner itself is inconsistent here. Its no-search path filters in SQL (`ownership_status = 'owned'`), which hides unknown values, while its search path maps them to owned and shows them. Sync pull coerces unknown values to `owned`, so the difference rarely shows. Whether to raise it with MyMediaScanner is the owner's call;
   - **creator** is `subtitle`, which MyMediaScanner's table shows as "Artist / Director" (`collection_table_view.dart`);
   - **media type** is read with `MediaType::from_stored`, MyMediaScanner's `MediaType.fromString`: lower-cased, and anything else (the legacy `dvd`, `''`) is Unknown. The stored text is never rewritten;
   - nulls read as empty, and a year that doesn't fit a `u16` is not shown.
   - `scanner-storage` now depends on `scanner-domain` for the read model. Dependencies still point inward.
5. **Shutdown.** The window drops the `Database` when it closes. That is safe in this slice because no files move while it is open. Import and restore from the window (P2.4) must close it first (`Database::close`), as the harness does.

## Consequences and tests

- **Storage:** `summaries_are_the_owned_live_items_read_for_the_collection_view` checks the fixture's 6 owned live items (the soft-deleted and wishlist items absent, an unknown ownership status kept), the Unicode title, the creator, `dvd` read as Unknown, nulls read as empty, and an out-of-range year.
- **Domain:** `stored_media_types_read_as_mymediascanner_reads_them`.
- **UI** (`--features ui-tests`):
  - an imported fixture shows 6 items, no demo label or demo controls, and the search finds `Ünïcødé`;
  - the demo is labelled as demo;
  - a damaged library shows why it couldn't be opened, and no rows;
  - an empty data folder starts an empty library.
  - The existing interaction tests pass unchanged, and `tests/real-window/check.py` still passes against the demo.
- **Argument parsing:** `the_demo_runs_unless_a_data_folder_is_given`.
- **Mutation check:** showing the demo footer in library mode fails 2 tests.
- This slice makes no change from the window, so it claims no persistence from the UI and no parity with MyMediaScanner's collection screen.

## Open

- P2.2: FTS5 search, paging, a cover grid and MyMediaScanner's sort and filter set over the real library.
- P2.3: add, edit, soft delete and restore from the window, through `logged_change`.
- P2.4: import and restore from the window, the unsupported-version screen, and the default data folder.
- P2.1: the logging framework (moved from Phase 1).
