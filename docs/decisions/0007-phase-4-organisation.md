# 0007: Phase 4 organisation, lending and interchange

Status: **proposed**. Date: 2026-12-27. Author: Paul Snow.

## Context

Phase 4 (P4.1–P4.6 in the [implementation plan](../IMPLEMENTATION_PLAN.md)) lets a user organise a collection, record what was paid and how far they have got, lend things out, tidy up, and bring lists in and out. It covers F07 and F08, and the local parts of F09 and F10.

This record is a plan; [Built](#built) says how far it has got. It was written from MyMediaScanner's source at the audited commit (`456c25d`), read only. What was changed there since is named where it matters.

What Phase 4 starts from:
- The library already has the tables for tags, shelves, locations, series, borrowers and loans, and an import brings their rows across. The window shows none of them.
- `sync_log` already knows how MyMediaScanner writes a change to each of them (record 0004), byte for byte. Nothing but tests has written one yet, except for a series that comes with an item.
- Lookups are off until turned on, and there is no service for films or TV but UPCitemdb (record 0006).

## What MyMediaScanner does

**Organising:**

| Part | Rules |
| --- | --- |
| Tags | A name and a colour. The detail panel shows every tag as a chip to switch on or off, and "New Tag" creates one and assigns it. No two tags may have the same name, and a deleted tag keeps its name taken. A removed assignment stays as a marked row, and comes back when it is assigned again |
| Shelves | A name and a description. Create, rename and delete; the items stay. The order on a shelf is changed by dragging, and is written as 0, 1, 2… for the whole shelf |
| Locations | A tree (room, shelf, box, slot). Add under another, rename and delete. An item has one, shown as its path |
| Series | They come only from a service's answer. A list with how many are owned of how many, and the owned items in order |

**Tracking:** condition, price paid, shop and the day it was acquired; its value today; progress in pages, chapters, episodes or minutes, from "Start" to "Mark complete", which also marks it as consumed, and "Reset". "Mark owned" moves an item from the wishlist and sets the day it was acquired to now.

**Lending:** choose or add a borrower, with an optional due date (14 days are suggested). Return, set or extend the due date, and see past loans. A borrower's page has the contact details, the loans, and how many are overdue.

**Tidying:** "Find duplicates" groups owned items with the same barcode, then those of the same year whose titles are at least 85 % alike. One is kept and the rest go to Trash. Trash can restore an item, or delete it forever after a question.

**In and out:** the collection as CSV or JSON. Lists from Goodreads, Discogs and Letterboxd (CSV) and Trakt (JSON): each row is looked up, shown, and saved if something was found.

**Dashboard:** the number of items, the average rating, what is being read or watched, the latest items, and a random pick by type, genre, length and "unrated only". Named searches are kept in the preferences, not in the database, so a backup doesn't bring them.

## What not to copy

Found while reading. Each is a rule here instead:

1. **An item is put on a shelf at position 0**, whatever is there already. Several then share a position, and their order is left to chance. Here it goes to the end.
2. **Deleting a location hides everything under it.** The places below keep a parent that is no longer shown, so they can't be reached. Here they move up to the deleted one's parent, and the question says so. Items keep showing the deleted location's name there; here they lose it, and the question says how many.
3. **An item can be lent twice at once** in principle: only the button is hidden, and the item's page can't read two loans. Here the write itself refuses.
4. **A borrower who still has something can be deleted**, without a question, and the loan then says "Unknown". Here that is refused until it is returned.
5. **"Overdue" means two things:** past the due date in most places, and lent for more than 30 days in the statistics, even without a due date. Here it is always the due date.
6. **"Delete forever" removes the item's row only.** Its tags, its places on shelves and its loans stay behind, pointing to nothing. See question 4.
7. **A list's rows are lost if nothing was found for them,** and also if several things were found. The preview counts them, but they can't be saved. The exit gate forbids that. See question 2.
8. **Rows without an ISBN or an IMDb ID aren't compared with the library,** so the same file imported twice adds them twice. They are stored with a made-up barcode, `import:<source>:<row>`, that would be enough to tell.
9. **No notification is ever shown.** The app asks for permission, but nothing calls the function that shows one. See question 6.
10. **Nothing in the window takes an item off a shelf or deletes a tag,** though the code for both is there. Here both have a button. Making a tag with a deleted one's name then has to bring that one back, because the database refuses a second.
11. **A loan is overdue on the very day it is due,** because that day is stored as its first minute. Here it is overdue once the day has passed, where the user is.

## Proposed decisions

1. **Reading comes first.** The first slice shows what an imported library already has, changing nothing. Each part's writing follows as its own slice.
2. **Every change goes through `logged_change`**, in one transaction with its log entry, in MyMediaScanner's form. A change that touches several rows is one transaction.
3. **The names in the table and grid stay in memory** (record 0005 item 19). Filters by tag, shelf, location and "lent" need more of each item there, so N02 to N05 are measured again when the first filter is added, with a library that has them.
4. **MyMediaScanner's own tests and sample files are the oracles:** its tests of the tables' rules and its four sample lists. The export is compared with one that MyMediaScanner wrote, because Dart writes a rating of four as `4.0` and Rust as `4`.
5. **Nothing here needs the network.** A list can be brought in with lookups off.
6. **A saved search is stored in `settings.json`,** as MyMediaScanner keeps it outside its database. Its form is MyMediaScanner's, so that a later phase could read one.

## Slices

One pull request each, with `main` as its base, tests first.

| Slice | What | What its tests must show |
| --- | --- | --- |
| 1. See it (P4.1–P4.3) | The detail panel shows an item's tags, shelves, location, series, purchase, value, progress and loans, read only | The populated snapshot's rows, without the deleted ones; a location, tag or borrower that is gone; nothing written |
| 2. Tags | Create, assign, remove, rename, delete; then, in its own pull request, a filter by tag | Assigning again after removing; a name that is taken, also by a deleted tag; the log |
| 3. Shelves | The list, create, rename, delete; add, remove, and reorder by keys and by dragging | Order kept across a restart; positions without gaps; the log (question 1) |
| 4. Locations | The tree, create, rename, move, delete; an item's location | No circle; what is below a deleted one; a deep tree |
| 5. Series | The list with owned of how many, and a series' items in order | The wishlist isn't counted; no total known |
| 6. Tracking (P4.2) | Condition, price, shop, dates and progress; the wishlist and "Mark owned". What an item is worth today is only shown: it comes from Discogs or PriceCharting, which need keys (Phase 5) | A price that isn't a number changes nothing; progress past the total; dates across time zones |
| 7. Lending (P4.3) | Borrowers, lend, due date, return, history, overdue, a filter for what is lent | A second loan refused; a loan that becomes overdue while the window is open; restart |
| 8. Tidying (P4.4) | Find duplicates; delete forever | Tags, shelves and loans of what is trashed or deleted; the full-text index after a real delete; 100,000 items |
| 9. Export (P4.5) | CSV and JSON | Byte for byte as MyMediaScanner's; quotes, line breaks, formulas |
| 10. Lists in (P4.5) | The four lists, with a preview, duplicates, errors by row, and Cancel | No row lost without a word; the same file twice; stopped half-way; quoted, damaged and Windows files |
| 11. Dashboard (P4.6) | Counts, what is in progress, the latest, a random pick; saved searches | An empty library; a saved search whose tag or genre is gone |
| 12. Several at once (P4.1) | Select several items and change them together | One transaction or a clear count of what was done; selection kept while sorting |
| 13. Evidence | The exit gate's table and the list of what is missing | |

Slice 8 is where the full-text index first sees a real `DELETE`: until now items were only marked.

## Built

### Slice 1: see it (2026-12-27)

The detail panel shows an item's tags, shelves, location, series, purchase, progress and loans, between the description and the details. It changes nothing. Empty lines and headings are left out, so an item that has none of it looks as before.

- `scanner_storage::organised` reads it with the other details, in the background. `organised.rs` in the app puts it into words, as a pure function of what was read, the time and the time zone.
- **What is deleted:** a tag, shelf, series or loan is left out. A location or borrower is still named, because the item or the loan still says so. MyMediaScanner does the same for a location, but calls such a borrower "Unknown".
- **What is damaged:** a location that isn't there is "No longer in your library". Locations that contain each other end where the circle closes; MyMediaScanner would follow them for ever. Two loans at once are both shown.
- **Money has no currency,** because none is stored. MyMediaScanner puts the sign of the computer's region before it.
- Also shown, and not on MyMediaScanner's page for an item: its shelves and its series.

**Shown by** two storage tests on the populated snapshot, five tests of the words, two window tests and the real window. Of 16 deliberate faults, 15 were caught, and one showed a gap in a test, which is closed.

**Not tried:** VoiceOver on the new lines, and a library that was used for years.

### Slice 2: tags (2026-12-27)

"Tags" in the detail panel opens a dialog with every tag. A click puts one on the item or takes it off; a new one is typed; each can be renamed, or deleted after a question. Each change is saved at once and logged as MyMediaScanner logs it.

- `scanner_storage::tags` makes the changes, `CollectionRows::change_tag` calls it, and `tags.rs` in the app is the dialog. A change of several steps is one transaction, and `sync_log::change_in` logs each step.
- **Making a tag whose name is taken** uses the tag that has it. MyMediaScanner's insert fails there, and its dialog doesn't say so. Names are compared exactly, as the database does, so "Gift" and "gift" are two tags.
- **A deleted tag comes back** when a tag with its name is made, because the database refuses a second one. Deleting marks only the tag, as in MyMediaScanner, so its assignments are still there. They are marked as removed first, or old items would have the tag again; only the item it is made for keeps it.
- **Renaming is new.** MyMediaScanner has no way to do it, and its `save` always inserts. A name that another tag has is refused. So is one that a deleted tag has, because the two would become one; the dialog says how to bring that one back.
- **Doing the same again** writes and logs nothing. MyMediaScanner logs each time.
- A tag's colour is kept but not shown or set. MyMediaScanner's window can't set one either.

**Shown by** eight storage tests, nine window tests and the real window. Of 28 deliberate faults, 23 were caught at first. Four showed gaps in the tests, which are closed, and one a guard that wasn't needed, which is gone.

**Not tried:** VoiceOver in the dialog.

#### The filter by tag

"More filters" has the tags below the genres, if there are any. An item matches if it has any of the chosen ones, as for genres. MyMediaScanner can't filter by tag.

- The collection is read with each item's tag IDs, in one query for all items, so filtering stays in memory (record 0005 item 19). The filter holds IDs: a renamed tag still filters.
- A chosen tag that is deleted stops filtering when the library is read again. Otherwise the list could be empty with nothing left to switch off.
- An item that loses the tag being filtered by leaves the list, and the selection goes with it. The Tags dialog stays on that item, so the tag can be put back.

**Shown by** tests at each level: the rule, the reading, and the window with a tag renamed, taken off and deleted while it filters.

**Not measured yet:** N02 to N05, with a library that has tags. The owner merged this on 2026-12-31 without the figures, because the screen was locked when they were to be taken. A slowdown would be put right in its own pull request. `make_library.rs` gives three items of four a tag, and `measure.py` also times the filter and a changed tag. On 100,000 items, without a window, reading all the tags takes about 77 ms and the dialog's list about 320 ms, which is in the background.

### Slice 3: shelves (2026-12-31, the item's side)

"Shelves" in the detail panel opens a dialog with every shelf. A click puts the item on one or takes it off, and a new one is typed. Each change is saved at once and logged as MyMediaScanner logs it.

- `scanner_storage::shelves` makes the changes, `CollectionRows::change_shelf` calls it, and `shelves.rs` in the app is the dialog.
- **An item goes to the end,** after the highest position there. An imported shelf may have gaps, and several items at 0, so the number of items isn't enough. An item in the trash keeps its place and counts.
- **An item can be taken off,** which nothing in MyMediaScanner's window does.
- **Taken over from later:** `a725195` (its issue #174). An item taken off a shelf is logged with the position it had. The audited version logged 0, and this app copied that until now (record 0004 item 5).
- **Two shelves may have the same name,** as in MyMediaScanner: the database doesn't refuse it, and "Top" may be in two rooms.
- The list shows no shelves, so after a change only the details are read again, not the library.

**Shown by** four storage tests, six window tests and the real window. Of 25 deliberate faults, 23 were caught at first; the other two showed one gap in the tests, which is closed.

**Not tried:** VoiceOver in the dialog.

### Slice 3: the Shelves screen (2027-01-01)

"Shelves" in the sidebar shows every shelf, and the items of the open one in order, in the collection's place. A shelf can be made (with a description), renamed and deleted there. An item is moved with Alt+Up and Alt+Down, with two buttons, or by dragging it onto another, whose place it takes. It can also be taken off, or shown in the collection.

- `scanner_storage::shelves` has the rules (`contents`, `move_to`, `make`, `rename`, `delete`), and `shelves_screen.rs` in the app is the screen.
- **There is one order,** by position and then by item ID, both for what is shown and for a move. An imported shelf may have several items at one position; moving one of them leaves the others as they were.
- **A move says "before this item" or "to the end"**, never a number, because the list that is shown leaves out what is in the trash. The whole shelf is then numbered 0, 1, 2….
- **What is in the trash isn't shown on its shelf,** but stays on it and comes back to its place. MyMediaScanner shows it there as if it weren't deleted, because it reads a shelf's items without looking at that. Its rewriting of a shelf, which first marks every item as removed and then brings back those it was given, would lose an item that its list left out; here a move can't take anything off.
- **Only the items that get another position are written and logged.** MyMediaScanner writes and logs the whole shelf each time. With keys, that would be the whole shelf at every press. The cost: if two devices change one shelf's order at the same time, what each of them logged is merged item by item, and several items may end at one position. That is repaired by the next move. Phase 6 should know of it.
- **A move is shown at once, and the moves are saved one after another,** because each depends on the one before. If one can't be saved, those after it are dropped, the stored order is shown again, and a message says why. Taking off waits in the same queue. Quitting waits for it too, and stays if a move fails, to say so; if the screen was left meanwhile, the window says it.
- **Items on the wishlist are shown,** as in MyMediaScanner, and marked as such here. They can't be shown in the collection, which leaves the wishlist out.
- **Renaming changes only the name,** as there. A description can't be changed later in either app.

**Shown by** seven storage tests, fifteen window tests and the real window, with a restart in between and a run that quits while the library is locked and three moves wait. Of 39 deliberate faults, 30 were caught at first. The others led to more tests, which catch them all, and to one correction: Cancel closed the dialog of a new shelf while it was being saved, and a failure then had nowhere to be shown. A review found two more faults, which are corrected and tested: quitting could lose moves that were shown but not saved yet, and a move that failed after the screen was left was never mentioned. Ten more faults were tried on that and on where the screens are told apart; three got past at first, and are caught now.

**Speed,** without a window, on a shelf of 10,000 items: reading it takes about 5 ms, moving an item by one place 7 ms, and from one end to the other 87 ms, all in the background.

**Not there:** quitting doesn't wait for a shelf that is being made or renamed, as it doesn't for the other forms. A drag doesn't scroll the list, so a long way needs the keys. MyMediaScanner's does.

**Not tried:** VoiceOver on the screen; a shelf with thousands of items in the window; a shelf changed here and then opened in MyMediaScanner.

### Slice 4: locations (2027-01-01)

"Locations" in the sidebar shows the tree of places in the collection's place, with the number of items in each. A place can be made, at the top or in another, renamed, moved and deleted. "Location" in the detail panel puts an item in one, or in none.

- `scanner_storage::locations` has the rules (`list`, `make`, `rename`, `move_to`, `delete`, `put`), `CollectionRows::change_location` calls them, and `locations.rs` in the app is the screen and its dialogs. One list, `Places`, draws the tree there, the choice of where to move a place, and the choice for an item.
- **A place can be moved,** which MyMediaScanner's window can't do. Itself and what is in it aren't offered, and the write refuses them too, so no circle can be made.
- **What is in a deleted place moves up** to the one above it, and its items have no location. The question says how many of each. It is one transaction, and each row is logged. Items in the trash lose the location too: restored later, they would point to a place that isn't there. The question doesn't count them.
- **A tree damaged elsewhere is shown whole.** MyMediaScanner leaves live places under deleted ones, and a merge could make two places contain each other. The first hang under the nearest live place above them. A circle is shown opened at the member with the first ID. Reading changes nothing; that is written only when a move would otherwise leave the circle closed.
- **An item's path leaves out deleted places above its own.** Its own is still named if it is deleted, as in MyMediaScanner, but the dialog then has nothing chosen, and saves nothing until something is.
- **Places side by side are ordered** by `sort_order`, then by name. Neither app can change `sort_order`; it is 0 for all that either makes.
- **Two places may have the same name,** as with shelves.
- **A dialog stays until its change is saved,** and shows there why it wasn't. Nothing is shown before it is saved, so no queue is needed as for shelves.
- **The sidebar's buttons are closer together,** because a third screen pushed "Game" out of view at 1024 × 700.

**Shown by** ten storage tests, ten window tests, one of the question's words and the real window, with a restart in between. Of 39 deliberate faults, 38 were caught at first. The other left the buttons enabled with no place chosen; the test now checks that too. A review found two more, both corrected: renaming a place that was gone said nothing, and a dialog was an empty box while it faded out. The tests can't see a dialog that is closing, so the second was only compared in screenshots of the real window.

**Speed,** without a window, with 2,001 places and 100,000 items: reading the tree takes about 29 ms, putting an item in a place 1 ms, moving a place 26 ms, and deleting one with 9,999 items 0.9 s, all in the background.

**Not there:** a list of the items in a place (MyMediaScanner has none either, and no slice has a filter by location yet), and changing the order of places side by side. Quitting doesn't wait for a change that is being saved, as for the other forms.

**Not tried:** VoiceOver on the screen and in the dialogs; thousands of places in the window; a tree changed here and then opened in MyMediaScanner.

## For the owner to decide

**Decided on 2026-12-27,** each as proposed:

- **1:** later corrections to MyMediaScanner are taken over when their part is built, and named here. The audited commit stays the base.
- **2:** any row of a list can be saved with what the file says. Books and music are also looked up if lookups are on, never at UPCitemdb.
- **5:** several items at once: add or remove a tag, put on a shelf, set a location, and move to Trash.
- **6:** overdue loans are shown in the window. The system's notifications come with the packaged app in Phase 9.

**Still open:** 3 (before slice 10), 4 (before slice 8) and 7 (before slice 9). The questions as they were asked:

1. **Which MyMediaScanner to follow** (question 5 of record 0006, which wasn't answered). It is now concrete. This port copies one of its faults on purpose: when an item is taken off a shelf, the log says that it was at position 0. MyMediaScanner has corrected that since (`a725195`, its issue #174). Slice 3 is the first to write it. Its search for duplicates was also made faster, with the same result (`3e839fd`). Proposed: keep the audited commit as the base, but take over later corrections to each part when its slice starts, and name them here. Before slice 3.
2. **Lists without a service.** Letterboxd and Trakt list films and series, which were looked up at TMDB, and that is in Phase 5. Proposed: a row can always be saved with what the file says, its title, author, year and ISBN. If lookups are on, books and music are also asked of Open Library and MusicBrainz, never of UPCitemdb, whose 100 requests a day one list would use up. Before slice 10.
3. **What a list means.** MyMediaScanner puts every row in the collection, also books marked "to read" and films that were only watched. It doesn't use the Goodreads rating and review, or the Discogs condition. Proposed: the preview asks whether to save to the collection or the wishlist, as a batch does, and ratings, reviews and conditions are kept. Before slice 10.
4. **Delete forever.** Proposed: the item goes with its tags, its places on shelves and its past loans, and the question says so. It is refused while the item is lent. Nothing is ever deleted by itself after some time, though the plan mentions it; MyMediaScanner doesn't either. Before slice 8.
5. **Changing several items at once.** The plan asks for it, but MyMediaScanner can't do it for the collection. Proposed: a small set, which is add or remove a tag, put on a shelf, set a location, and move to Trash. Before slice 12.
6. **Notifications for overdue loans.** Proposed: a badge and a count in the window now, and the system's notifications with the packaged app in Phase 9. macOS is expected to tie the permission to a packaged app, which has to be checked there. Before slice 7.
7. **Reading back an exported file.** The plan says "native collection import/export", but MyMediaScanner only exports. Its CSV and JSON leave out tags, shelves, loans and more. Proposed: export only; a backup is what brings a library back whole. Before slice 9.

Slices 1 and 2 need none of these.
