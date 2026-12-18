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

6. **Columns and sorts (P2.2, second slice).** The table follows MyMediaScanner's `collection_table_view.dart` and `collection_provider.dart`:
   - **Columns:** Title, Artist / Director, Type, Format, Barcode, Added and Rating, plus Year after Type. MyMediaScanner sorts by year from a menu, not a column. The Year column stands in for that menu until the cover grid, which needs a sort control of its own, brings one.
   - **Default sort:** Added, newest first. Kit cycles a header through descending, ascending and back to no arrow. No arrow means MyMediaScanner's default, newest first. When the columns are rebuilt (a text-size change), the arrow shows on Added again: the same sort, now marked. Kit's first click sorts descending, where Flutter's sorts ascending.
   - **Sort rules:** text compares lower-cased, a missing year or rating reads as 0, and the media type sorts by its Dart enum name (book, film, game, music, tv, unknown). Ties go to the item ID, so rows never jump; MyMediaScanner's sort isn't stable. Comparison is by code point, where Dart compares UTF-16 code units; the two orders differ only for characters outside the Basic Multilingual Plane. Lower-casing uses Rust's Unicode rules, which can differ from Dart's for a few characters.
   - **A deliberate difference:** MyMediaScanner's Artist / Director and Format headers set `subtitle` and `format`, which its sort doesn't handle, so they sort by date added. Here they sort by their own text. Raising this with MyMediaScanner is the owner's call. The same headers also leave its sort menu with a value that isn't one of its items, which a debug build may reject.
   - **Added** is `DateFormat.yMMMd()` in English ("Dec 6, 2025"), the only locale MyMediaScanner supports, in local time. It is formatted with `jiff`, already in the build through `gpui-component`. The system zone is read once, when the table is created: jiff re-reads it every few minutes, and cell text is built in `render`. A date that can't be represented is blank.
   - **Rating** is a star and one decimal, blank without a rating. Dart's `toStringAsFixed(1)` rounds an exact half away from zero, and Rust's formatting rounds it to even, so x.25 and x.75 are rounded first (2.25 shows 2.3, as in MyMediaScanner).
   - **Column order:** the delegate keeps its columns in on-screen order (`move_column`). Before this, a dragged header moved without its cells, and its sort applied to the wrong field. That bug was there from Phase 0.
   - **Demo items added in the session** are dated now, so they are the newest, as a new item is in MyMediaScanner. Before, they were dated 1970 and sorted last.
   - **Widths** fit all eight columns in the default window (978 px at 100%), and they grow with the in-app text size, which resets widths you dragged. At fixed widths, a header's label pushed its sort button past the column's edge, where a click resizes the column instead.
   - Search still runs in memory and keeps the chosen sort. MyMediaScanner orders full-text results by rank, ignoring the sort; that comes with FTS5 search.

## Consequences and tests

- **Storage:** `summaries_are_the_owned_live_items_read_for_the_collection_view` checks the fixture's 6 owned live items (the soft-deleted and wishlist items absent, an unknown ownership status kept), the Unicode title, the creator, `dvd` read as Unknown, nulls read as empty, and an out-of-range year.
- **Domain:** `stored_media_types_read_as_mymediascanner_reads_them`; `sorts_as_mymediascanner_sorts_its_collection`. The `n03` latency measurement is pinned to the title sort behind its Phase 0 baseline.
- **Storage:** the summaries test also checks `date_added` and `user_rating`.
- **Formatting:** `dates_added_read_as_mymediascanner_shows_them` (UTC and UTC−8, and an unrepresentable date); `ratings_show_one_decimal_as_mymediascanner_does`, with the expected values checked against Dart 3.
- **UI** (`--features ui-tests`):
  - an imported fixture shows 6 items, no demo label or demo controls, and the search finds `Ünïcødé`;
  - the demo is labelled as demo;
  - a damaged library shows why it couldn't be opened, and no rows;
  - an empty data folder starts an empty library;
  - `the_library_has_mymediascanners_columns_newest_first`: the columns, the arrow on Added, the dates and the rating, a third header click back to newest first, and every sort button inside its header, at 100% and 160% text. Mutations fail it: a third click that goes to Title, and Year at 60 px;
  - the add-item keyboard test also checks that a new item is first, dated today;
  - `a_moved_column_keeps_its_cells_and_its_sort`, which failed before the fix.
  - The existing interaction tests pass. One keyboard test now expects newest first, so Kind of Blue comes before Homogenic. `tests/real-window/check.py` still passes against the demo (74 steps), and a real-window screenshot of the imported fixture shows the new columns.
- **Argument parsing:** `the_demo_runs_unless_a_data_folder_is_given`.
- **Mutation check:** showing the demo footer in library mode fails 2 tests.
- This slice makes no change from the window, so it claims no persistence from the UI and no parity with MyMediaScanner's collection screen.

## Open

- P2.2: FTS5 search (ranked, as in MyMediaScanner), the cover grid with a sort control, and the year, rating and genre facets. The lent and ripped filters come with their features. Paging waits for the P2.5 measurements: MyMediaScanner loads the whole collection and sorts in memory.
- P2.3: add, edit, soft delete and restore from the window, through `logged_change`.
- P2.4: import and restore from the window, the unsupported-version screen, and the default data folder.
- P2.1: the logging framework (moved from Phase 1).
