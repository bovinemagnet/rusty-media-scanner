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
     - the demo label, the stress toggle, the add-item button and the demo artwork are absent, and the footer says "Your library" (and "Read-only for now" until decision 11, which put Trash there);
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
   - **Columns:** Title, Artist / Director, Type, Format, Barcode, Added and Rating, plus Year after Type. MyMediaScanner sorts by year from a menu, not a column. The Year column came in as a stand-in for that menu. The menu now exists (decision 9), and the column stays: the year is worth seeing in the table.
   - **Default sort:** Added, newest first. Kit cycles a header through descending, ascending and back to no arrow. No arrow means MyMediaScanner's default, newest first. When the columns are rebuilt (a text-size change), the arrow shows on Added again: the same sort, now marked. Kit's first click sorts descending, where Flutter's sorts ascending.
   - **Sort rules:** text compares lower-cased, a missing year or rating reads as 0, and the media type sorts by its Dart enum name (book, film, game, music, tv, unknown). Ties go to the item ID, so rows never jump; MyMediaScanner's sort isn't stable. Comparison is by code point, where Dart compares UTF-16 code units; the two orders differ only for characters outside the Basic Multilingual Plane. Lower-casing uses Rust's Unicode rules, which can differ from Dart's for a few characters.
   - **A deliberate difference:** MyMediaScanner's Artist / Director and Format headers set `subtitle` and `format`, which its sort doesn't handle, so they sort by date added. Here they sort by their own text. Raising this with MyMediaScanner is the owner's call. The same headers also leave its sort menu with a value that isn't one of its items, which a debug build may reject.
   - **Added** is `DateFormat.yMMMd()` in English ("Dec 6, 2025"), the only locale MyMediaScanner supports, in local time. It is formatted with `jiff`, already in the build through `gpui-component`. The system zone is read once, when the table is created: jiff re-reads it every few minutes, and cell text is built in `render`. A date that can't be represented is blank.
   - **Rating** is a star and one decimal, blank without a rating. Dart's `toStringAsFixed(1)` rounds an exact half away from zero, and Rust's formatting rounds it to even, so x.25 and x.75 are rounded first (2.25 shows 2.3, as in MyMediaScanner).
   - **Column order:** the delegate keeps its columns in on-screen order (`move_column`). Before this, a dragged header moved without its cells, and its sort applied to the wrong field. That bug was there from Phase 0.
   - **Demo items added in the session** are dated now, so they are the newest, as a new item is in MyMediaScanner. Before, they were dated 1970 and sorted last.
   - **Widths** fit all eight columns in the default window (978 px at 100%), and they grow with the in-app text size, which resets widths you dragged. At fixed widths, a header's label pushed its sort button past the column's edge, where a click resizes the column instead.
   - Search still runs in memory and keeps the chosen sort. MyMediaScanner orders full-text results by rank, ignoring the sort; that comes with FTS5 search (decision 7).
7. **A library searches as MyMediaScanner does (P2.2, third slice).** It follows the three paths of MyMediaScanner's `watchAll` (`media_item_repository_impl.dart`) and `collection_provider.dart`:
   - **Blank text, or spaces alone:** the sorted collection.
   - **Under two UTF-16 units after trimming** (Dart's `length`): the untrimmed text, lower-cased, anywhere in the title, with the chosen sort (`TextMatch::Title`). MyMediaScanner sorts this path in SQL, where titles compare case-sensitively; here they compare lower-cased.
   - **Two or more:** the full-text index, best match first (`ORDER BY rank`, then rowid). The chosen sort is ignored, as in MyMediaScanner; the header arrow stays and applies again once the search is cleared. The media type is filtered afterwards, and wishlist IDs drop out because they aren't loaded (`catalogue::ranked`).
   - **The query** is MyMediaScanner's `_buildFtsQuery`: every word quoted, the last as a prefix (`media_items::search_ids`; `search` for the harness uses the same rule and order). The index holds title, subtitle, description, publisher and genres with the default tokenizer, so accents fold ("nandu" finds "Ñandú"), words match from their start, and a word of punctuation alone is ignored inside a longer query.
   - **No barcodes:** the index has no barcode, so a library search can't find one, as in MyMediaScanner. The library's hint is MyMediaScanner's, "Search collection…". The demo keeps its in-memory word search and hint.
   - **Where it runs:** `search_ids` runs on the database worker from the background executor, under the same generation counter, so the latest query wins. A search that can't run shows "The search couldn't run: …" as an alert, and the next query clears it.
   - **No debounce yet.** MyMediaScanner waits 300 ms; the generation counter keeps results correct without one, and the P2.5 measurements decide.
   - **Found on the way:** MyMediaScanner's full-text update triggers damage the index on any edit; Rust schema 2 fixes that (record 0004 item 18, PR #50). Ranked search waits for it.
8. **"More filters" follows MyMediaScanner's facets (P2.2, fourth slice).** A dialog with a year range, a minimum rating (Any, 2.0+, 3.0+, 4.0+, 4.5+) and genres, in both modes. Each change applies at once. The active filters show on their own line under the search row ("Filters: year · rating · genre×2"): beside the button, they squeezed the search box to 22 px at 800×500 and 160% text.
   - **Rules** (`Facets::admits`, from `collection_provider.dart`): bounds are inclusive; an item without a year fails either bound, and an unrated one fails a minimum; any chosen genre matches, exactly. Facets apply after the search, to `query` and `ranked` alike, so full-text results keep their rank order.
   - **Genres on offer** follow MyMediaScanner's later fix (`fdbdbee`, after the audited `456c25d`): those of the items of the chosen media type, ignoring the search and the facets, plus any chosen genre no item has. At the audited commit, choosing a genre hid the others. The order is Dart's, by UTF-16 code unit. The list is found with the rows on the background executor: about 10 ms for 100,000 items with three genres each (release build, Apple Silicon). Every genre is a button, so with 2,000 genres a frame takes about 28 ms while the dialog is open (the same build, in a window test), against under 1 ms with it closed. P2.5 should look at that again.
   - **Years** are read as Dart's `int.tryParse` reads them (`parse_year`, pinned to a table taken from Dart 3), including its trimming, sign and `0x` forms. Other text sets no bound.
   - **Stored genres** are read as `_parseStringList` does: the strings of an array, else none. Invalid JSON also reads as none; MyMediaScanner's `jsonDecode` would throw there.
   - **Years out of range:** a stored year outside 0–65535 reads as no year here, so it fails any bound; MyMediaScanner would compare it.
   - **Deliberate difference:** "Clear facets" empties the year boxes. From its code, MyMediaScanner's keep showing the old years, because `initialValue` is only read once (not checked in the app).
   - **Adding a demo item** clears the facets too, so they can't hide the new item.
   - **Not in this slice:** saved searches, which need a place to be stored, and Lent out, Ripped and rip status, which need the other tables (owner: later).
9. **A sort control, as MyMediaScanner's (P2.2, fifth slice).** A menu (Date Added, Title, Year, Rating) and a direction button, from `sort_selector.dart`. They sit on the line under the search row, with the active filters, so they will serve the cover grid too. The filters stay on one line, cut short if there's no room: wrapped, they left no space for a row at 800×500 and 160% text.
   - **A new field keeps the direction**, as in MyMediaScanner's `setSort`: going from newest first to Title gives Z to A.
   - **The control and the headers agree.** Both are drawn from the query. Kit keeps its own copy of the header arrows, so a sort from the menu rebuilds the columns (`CollectionRows::sort_by`), at the widths on screen so that dragged ones survive. A text-size change still resets them.
   - **A header can sort by a field the menu doesn't offer** (Artist / Director, Type, Format). The button then names that field and the menu ticks nothing. MyMediaScanner's dropdown is left with a value that isn't one of its items there (decision 6).
   - A full-text search still ignores the sort (decision 7).
   - **Seen on the way, not changed:** at 800×500 and 160% text, the title row's Help and Light / dark buttons run past the window's right edge. F1 still opens the help.
10. **A grid of cards, as MyMediaScanner's, without covers yet (P2.2, sixth slice).** Two buttons beside the sort control switch between the grid and the table (`collection_grid.rs`).
   - **One state, two views.** The table's `TableState` stays the only owner of rows, query and selection, and the grid draws from it. The selected item, search, filters and sort carry over. New results bring the selected card into view, or the first one, as the table does. So does any change in the grid's width or height. When a whole card doesn't fit, its lower end shows, where the title is.
   - **Layout** follows Flutter's `SliverGridDelegateWithMaxCrossAxisExtent.getLayout` with MyMediaScanner's numbers: at most 200 px wide, 12 px gaps, 16 px padding, a 0.65 ratio. The columns depend on the space, so the list is built while the space is being laid out (`canvas`), not a frame later. Only the rows in view are drawn, also with 100,000 items.
   - **A card** shows the type, the rating, two lines of title and the year, with MyMediaScanner's Classic media colours, and reads as its `_semanticLabel` does ("Arrival, Film, 2016, Rated 2.3"). White on its TV orange and Book green has low contrast at this size; that is MyMediaScanner's choice, kept.
   - **Keyboard:** the arrows, Home, End, Page Up and Page Down move by card, row and page and stop at the ends. Esc clears the selection. MyMediaScanner has no keys for its grid beyond moving the focus. Down in the search box goes to the view on screen, and switching views takes the focus along: focus on a view that is gone would leave every shortcut dead.
   - **No covers yet.** Every card has the placeholder of MyMediaScanner's default theme, a plain "no image" icon. Most cover URLs point at other companies' servers, and the app makes no network request today. Covers need an HTTP client (a record 0001 decision), a bounded cache on disk and in memory, and a decision on when the app may contact those servers.
   - **The table stays the starting view** until cards have covers. MyMediaScanner starts with the grid and remembers the choice. Remembering it here waits for the saved window settings (P2.5), like the text size.
   - **Not in this slice:** the Lent, Ripped and TMDB badges and the card's context menu, which need their features.
   - **Icons:** GPUI Kit bundles about 100 of its icons. Any other name compiles and then draws as nothing, which only a real-window screenshot showed. `icons.rs` adds the ones the app needs, under test.
11. **The first change from the window: delete, and restore from Trash (P2.3, first slice).**
   - **Why together.** Without the trash, an item deleted from the window could only be brought back with a developer tool.
   - **Delete** is in the detail panel, and on Delete and Backspace in the table and the grid (MyMediaScanner's keys, which it has in its table only). In the search box those keys edit the text. The question is MyMediaScanner's "Delete item?", but it names the item and says it can be restored.
   - **Trash** lists the deleted items, the last one deleted first, with MyMediaScanner's line ("FILM • Trashed Dec 18, 2026 6:14 AM"). MyMediaScanner has it under Settings; here it is in the sidebar until there are settings. Deleted wishlist items are listed too, as in MyMediaScanner. The collection leaves the wishlist out, so restoring one doesn't show it there.
   - **Sync log.** A delete is logged with the full row. A restore is logged as an update with the full row, as `MediaItemRepositoryImpl.restore` does. Unlike MyMediaScanner, restoring an item that isn't deleted changes and logs nothing.
   - **Saving.** `CollectionRows::change` runs the write on the database worker from the background executor, then reads the whole library again. Nothing on screen changes before the save. A failure is an alert in the window and in Trash, and the item stays.
   - **Your place.** The selection is cleared after a delete, as in MyMediaScanner's detail panel, and the list stays where it is. A new search, filter or sort still starts at the top.
   - **Enter.** Kit's dialogs take Enter for themselves, so Enter on a focused Cancel confirmed the delete. A real-window screenshot showed it; the first tests had accepted it. In the `DialogButtons` key context Enter now presses the focused button, and Cancel has the focus first. The add-item and filter dialogs kept Kit's behaviour until item 13.
   - **Not in this slice:**
     - "Delete forever": MyMediaScanner doesn't log it, and purging is P4.4;
     - the TMDB mirror: MyMediaScanner also removes a deleted film from the linked TMDB account when that is switched on. That is network work and comes with its feature;
     - undo, which MyMediaScanner doesn't have here either;
     - logging, which came next (item 12).
12. **A log with redaction (P2.1).**
   - **Where.** Standard error, and with a library also `DIR/logs/rusty-media-scanner.log`. The demo writes no file. A file that would pass 1 MiB is set aside as `.old`, replacing the one before, so the log takes about 2 MiB at most. If the file can't be written, the app carries on without it.
   - **What.** The start, a library opening (counts), each delete and restore by item ID, failures, the place of a panic, and warnings and errors from GPUI and Kit. The app logs from `info`, everything else from `warn`.
   - **What never.** Titles, barcodes, search text, values from the library, secrets, or an error's full message. SQLite's messages quote search text, values and whole statements, so record 0004's rule (storage errors never carry row values) holds for our own variants but not for the SQLite text inside them. `StorageError::for_log` gives only a code and fixed words. It has no catch-all, so a new variant has to decide. The window still shows the full message.
   - **In the writer.** An event stays on one line, so logged text can't look like another event, and the home folder is written as `~`.
   - **Where the calls are.** In the app, where a result is handled. The storage and domain crates don't log.
   - **Crates.** `tracing`, already in the build through Kit, and `tracing-subscriber` with only `fmt` and `tracing-log`. GPUI logs through `log` and Kit through `tracing`, and both arrive. This adds five crates to the lock file, all MIT. MyMediaScanner has no log to match: it prints network requests in debug builds only.
   - **Not yet.** Removing credentials and tokens from URLs comes with the HTTP client. GPUI's and Kit's own warnings are kept as they word them, so check them again when the app starts opening URLs (GPUI logs a URL it can't open). The window doesn't say where the log is; that belongs with the settings. `ImportError` and `SnapshotError` need their own `for_log` before P2.4 logs them.
   - **Known limits.**
     - GPUI's `log_err` and `detach_and_log_err` log an error's full text, so they must not be used on a storage result.
     - A line is written on the thread that logs it, so a GPUI warning during a frame writes to the file on the main thread. Such warnings are rare.
     - The `logs` folder is made before the library is checked, so a folder that is then refused has one too.
     - Two windows on one folder each set the file aside for themselves, so one can go on adding to the `.old` file.
13. **Adding by hand and editing (P2.3, second slice).**
   - **One form for both**, with the fields, suggestions and resolution rules of MyMediaScanner's `EditableMetadataForm`. The rules are pure functions in `scanner_domain::item_form`. The demo keeps its small form. "Search online" comes with the providers (Phase 3).
   - **Read afresh.** An edit reads the item from the database when the form opens, not from the rows on screen, which leave fields out and change others (an unknown type, an out-of-range year).
   - **Only what changed is written**, with `updated_at`, and the update is logged with the full row. MyMediaScanner writes the whole row back. A box nobody touched keeps the stored value, even one the box can't show: a one-line box drops line breaks. The resolution is changed inside `extra_metadata` by SQLite's JSON functions, so the other keys keep their order and values.
   - **An item added by hand** is stored as `ManualAddScreen` stores it: a `MANUAL-` barcode with its own UUID, owned, and acquired now. `media_items::add` sets `acquired_at` for every item it adds, as `SaveMediaItemUseCase` does for owned ones.
   - **Where it differs from MyMediaScanner, on purpose:**
     - a blank title is refused. MyMediaScanner adds the item as "Unknown", and puts the old title back on an edit;
     - a year that isn't a number is refused. MyMediaScanner clears the year without saying so;
     - a save with no change writes and logs nothing. MyMediaScanner marks the item as changed, and syncs it;
     - a stored type it doesn't know (`dvd`) stays as stored unless you pick another. MyMediaScanner saves it as `unknown`.
   - **Nothing typed is lost.** The form closes only once the save has worked. A failure, or an item that has gone, is an alert beside the buttons. Esc and Cancel wait while it is saving, and a click outside does nothing. Esc and Cancel don't ask before dropping changes, and neither does MyMediaScanner.
   - **Afterwards.** An edited item stays selected and is brought into view. If it no longer matches the search or filters, nothing is selected. An added item clears both and is selected.
   - **Keys.** Enter saves from a one-line box, presses the focused button, and starts a new line in the description. Kit's text area takes Tab as text, which would trap the keyboard, so in the form Tab and Shift+Tab move between the fields. Enter now presses the focused button in the demo form and the filters too.
   - **Small windows.** The heading's buttons wrap, and its tagline is left out when there is little height for the text size. Help and Light / dark ran off the edge before.
   - **The log** has "item edited" and "item added", by ID.

## Consequences and tests

- **Storage:** `summaries_are_the_owned_live_items_read_for_the_collection_view` checks the fixture's 6 owned live items (the soft-deleted and wishlist items absent, an unknown ownership status kept), the Unicode title, the creator, `dvd` read as Unknown, nulls read as empty, and an out-of-range year.
- **Domain:** `stored_media_types_read_as_mymediascanner_reads_them`; `sorts_as_mymediascanner_sorts_its_collection`. The `n03` latency measurement is pinned to the title sort behind its Phase 0 baseline.
- **Storage:** the summaries test also checks `date_added` and `user_rating`.
- **Search:** storage `search_ids_follow_mymediascanners_full_text_search` (rank order, prefix only on the last word, accents, punctuation, no barcode, quotes); domain `search_takes_mymediascanners_three_paths`; UI `library_search_follows_mymediascanners_full_text_search` ("Fixture" gives the 6 owned items in rank order, "nandu" the novel, a barcode nothing, "m" 4 titles; the library's hint) and `a_search_that_cannot_run_says_so` (a mutation that hides the error fails it). The real window ranks "Fixture" the same way.
- **Facets:** domain `facets_filter_as_mymediascanner_does`, `facet_genres_are_those_of_the_type_in_darts_order`, `facet_labels_read_as_mymediascanners` and `years_are_read_as_dart_reads_an_int` (mutations of a bound, the genre order and the trimming each fail one); storage, the genres in the summaries test; UI `more_filters_narrow_a_library_as_mymediascanners_facets_do`, `more_filters_stay_reachable_in_a_small_window_at_large_text`, `active_filters_leave_the_search_row_usable_in_a_small_window`, `more_filters_show_what_is_chosen_and_work_from_the_keyboard` and the add-item test.
- **Sort control:** UI `the_sort_menu_orders_the_collection_as_mymediascanners_does` (the choices, the kept direction, the header following the menu and the menu following a header, a dragged width, and the keyboard). Mutations fail it: not rebuilding the columns, and losing the widths. `active_filters_leave_the_search_row_usable_in_a_small_window` also checks the control and the table's height at 800×500 and 160% text.
- **Grid:** unit tests of the layout (worked out by hand from Flutter's code), the key moves and the card label; `every_icon_the_app_draws_is_bundled`; UI `the_grid_shows_the_same_items_and_keeps_the_selection`, `the_grid_is_worked_from_the_keyboard`, `the_grid_draws_only_the_cards_in_view` (100,000 items), `the_grid_scrolls_with_the_wheel_and_keeps_the_selection_in_view`, `the_grid_says_why_it_is_empty`, `a_library_that_cannot_be_opened_shows_why_in_the_grid_too` and `the_grid_stays_usable_in_a_small_window_at_large_text`. Eleven mutations each fail a test. `tests/real-window/check.py` now covers the grid (90 steps). VoiceOver hasn't been tried on it, and scrolling frame times are not measured yet (P2.5, N04).
- **Delete and restore:** storage `restoring_an_item_logs_an_update_and_puts_it_back_in_search_once` and `the_trash_lists_deleted_items_newest_first`; UI `an_item_is_deleted_after_a_question_and_restored_from_the_trash` (including a second window on the same folder), `delete_and_backspace_ask_only_from_the_results`, `deleting_and_restoring_work_with_the_keyboard_alone`, `a_change_that_cannot_be_saved_says_so_and_changes_nothing`, `deleting_far_down_a_long_list_keeps_your_place`, `restore_stays_in_reach_beside_a_long_title_at_large_text` and `the_demo_has_nothing_to_delete`. Eleven mutations each fail a test. `tests/real-window/check.py` now also deletes and restores in a temporary imported library, starts the app again and checks the `sync_log` rows (132 steps in all).
- **Log:** unit tests of the levels, one event per line, the home folder, secrets, panics, the size limit and a file that can't be written; storage `errors_are_written_to_the_log_without_what_they_quote`; UI `the_log_says_what_changed_by_id_and_never_by_title`, `failures_are_logged_without_the_users_text` and `a_library_that_cannot_be_opened_is_logged_without_its_folder`. Thirteen mutations each fail a test. The tests share one log for the process, as the app has: `tracing` caches for every thread whether a call is wanted, and with a log per test a neighbouring test could silence a call (it failed in CI, and in 39 of 60 runs here before the fix). `tests/real-window/check.py` reads the file after a run and a restart. Tried by hand in the real app: a panic, a warning through `log`, a read-only data folder (the window still shows why) and the demo (no file).
- **Add and edit:** domain tests of the labels, suggestions and resolutions; storage `an_edit_writes_only_what_changed_and_logs_the_full_row`, `a_resolution_leaves_the_rest_of_the_extra_metadata_as_it_was`, `an_edit_of_a_missing_or_deleted_item_or_with_no_change_writes_nothing` and `an_item_added_by_hand_is_stored_as_mymediascanner_stores_it`; eleven UI tests, from `an_edit_is_saved_and_shown_and_keeps_what_it_did_not_change` to `the_form_stays_usable_in_a_small_window_at_large_text`. Nineteen mutations each fail a test. `tests/real-window/check.py` edits and adds in the temporary library, and checks the stored row, the `sync_log` rows and the log, and what a restart shows (173 steps in all, 181 with screenshots). Tabbing through the form at 800×500 and 160% text was also tried in the real window: each field comes into view. VoiceOver hasn't been tried on the form.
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
- The first slice made no change from the window, so it claimed no persistence from the UI and no parity with MyMediaScanner's collection screen.

## Open

- P2.2: covers in the grid and the detail panel. Saved searches are P4.1 in the plan, so they are no longer listed here. The lent and ripped filters come with their features. Paging waits for the P2.5 measurements: MyMediaScanner loads the whole collection and sorts in memory.
- P2.3: the rest of the detail panel (rating, review and the other fields).
- P2.4: import and restore from the window, the unsupported-version screen, and the default data folder.
