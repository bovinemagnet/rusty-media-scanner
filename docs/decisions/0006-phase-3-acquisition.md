# 0006: Phase 3 acquisition, metadata and batches

Status: **accepted** (the owner closed Phase 3 on 2026-12-27). Date: 2026-12-26. Author: Paul Snow.

## Context

Phase 3 (P3.1–P3.5 in the [implementation plan](../IMPLEMENTATION_PLAN.md)) lets a user scan or type a barcode, look it up, check what was found, and save it, one item at a time or in a batch. It covers F04 and F06, and the first part of F05.

This record is a plan; [Built](#built) says how far it has got. It was written from MyMediaScanner's source at the audited commit (`456c25d`), read only.

What Phase 3 starts from:
- `scanner_domain::barcode` already has MyMediaScanner's normalisation, cache key and type detection.
- The library already has the `barcode_cache`, `batch_sessions` and `batch_queue_items` tables, and an import brings their rows across. Nothing in the app read or wrote them before this phase.
- `SecretStore` has MyMediaScanner's key names, but only an in-memory store. The keychain adapter was moved to Phase 9.
- Covers are the only network access, through `ureq` (record 0001), and are off until turned on.

## What MyMediaScanner does

**Which source is asked, in order:**

| Barcode | Order |
| --- | --- |
| IMDb ID | TMDB, then UPCitemdb |
| ISBN, or ISBN mode | Google Books, then Open Library, then UPCitemdb |
| Film or TV chosen | UPCitemdb for a title, then TMDB by that title; the UPCitemdb result alone if TMDB has nothing |
| Music chosen | MusicBrainz (cover from the Cover Art Archive), then Discogs, then UPCitemdb |
| Game chosen | UPCitemdb for a title, then IGDB by that title |
| Anything else | MusicBrainz, then UPCitemdb to classify it, then the source for that type |

**Rules to keep:**
- At most 5 candidates are offered. One result is taken as it is. Several MusicBrainz releases are ranked, and the best is taken only if it is clearly ahead (the only official one, or a score of at least 95 and 20 more than the next).
- MusicBrainz and Discogs are asked at most once every 1.1 seconds. A 503 from MusicBrainz moves on to Discogs (it also sets a 10-second flag, which nothing checks before the next request). A 429 from Google Books rests it for 15 minutes.
- Requests time out after 15 seconds, to connect and to receive.
- Answers are cached by barcode for 7 days. A cached answer from a source that can't be right for the barcode (a music answer for an ISBN) is dropped.
- A scanner that sends Enter twice is ignored the second time: the same value within 300 ms.
- The scan field takes only digits, X and T (for ISBN-10 and IMDb IDs). ISBN mode treats any barcode as a book.
- The kinds of media are switches, all on at first. The lookup is given a kind only if one is left on, not counting games.
- Before saving one item, a duplicate is looked for by barcode, then by title (the same but for upper and lower case) and year, and the user is asked. It also has a test for titles 85% alike, but only the same titles ever reach it.
- Inside a batch, barcodes are compared in lower case and without leading zeroes.
- A batch survives a restart. Its undo and redo don't.
- Missing covers are looked for by barcode, then by title. Only a single, certain match is used, never one of several.

**Sources that MyMediaScanner asks without a key:** MusicBrainz, the Cover Art Archive, Open Library and Google Books (a key is optional there, but see [Slices](#slices)). **Sources that it asks only with one:** TMDB, Discogs and UPCitemdb. Film, TV and game barcodes therefore find nothing there until there are keys. UPCitemdb's trial plan, whose address MyMediaScanner uses, needs none (slice 6a).

**Found by reading the source, not by running it, and not to be copied:**

| In MyMediaScanner | Here |
| --- | --- |
| A failed request looks the same as "not found": errors are only written to the debug log | "Not found", "offline", "the source is busy", and "the key was refused" are different answers, as F05 asks |
| In batch mode, a barcode with several matches takes the first one by itself, and is queued as confirmed even if it is already in the collection | Duplicates are checked for every kind of answer. Whether to pick the first is question 4 |
| In batch mode, a typed barcode that is already in the collection isn't queued: the screen stops to offer "Scan again" or "Add anyway" | It is queued as a duplicate, which the queue already has a status for |
| A batch saves everything as owned, whatever was chosen on the Scan screen | The choice is asked for when the batch is saved (slice 9) |
| The scan looks in the collection for the barcode as typed, while items are saved with the normalised one, so an 11-digit scan can miss its duplicate (when saving one item, the later check finds it; a batch has no later check) | The normalised barcode is searched for |
| "Save all" records which items were saved only when it ends, so a crash part-way saves them again after a restart | Each item is saved and marked in one transaction |
| The UPCitemdb title used to search TMDB is cached first, so a second scan of a film with several matches shows the UPCitemdb entry and not the choices | Only the answer that was used is cached |
| If the TMDB title picked isn't in the repeated search, the first result is used instead | The title picked, or an error |
| A queued item forgets a music candidate's country, label, catalogue number, track count, status and packaging | To decide with the queue: the JSON must stay readable by MyMediaScanner |

Raising these with MyMediaScanner is the owner's call.

## Proposed decisions

1. **Looking things up is off until it is turned on,** separately from covers, with a sentence saying which services are asked and that they receive the barcode or title. Scanning, duplicate checks and saving by hand work without it (N07). After that, a request is made only when the user scans, searches or asks for missing covers.
2. **Sources without keys come first.** Music and books work end to end before any key is needed.
3. **Keys go in the macOS login keychain,** through the `SecretStore` port, before the first source that needs one. The spike in record 0003 showed that this works without `unsafe`, and that a rebuilt debug app loses access, so debug builds use their own service name. The adapter goes in `crates/platform`, made for it, as in ARCHITECTURE §2. `security-framework` is a new dependency, so its licences are checked with `cargo deny` first. The signed app's keychain stays in Phase 9.
4. **`ureq` again, on background tasks.** No async runtime. A request under way can't be stopped, so cancelling drops its answer (the generation counter that queries already use), and the timeouts bound it. The transport is one function that tests replace, as for covers; a test that reaches the network fails. The covers' rules apply too: HTTPS and public addresses only, at each redirect (record 0005 item 23).
5. **The new crate is `crates/integrations`,** made with the first source. Answers are turned into metadata by pure functions tested on saved answers. The rules for order, ranking and fallback go in the domain crate.
6. **Requests name the app and its public repository** (`RustyMediaScanner/<version> (<repository address>)`), as MyMediaScanner does with its own. MusicBrainz asks for a way to make contact. No email address is sent.
7. **Logs hold the source, the status and the time taken.** Never a barcode, a title, an address with a query, or a key.
8. **An edit made while a lookup is running is never overwritten** by its answer.

## Slices

One pull request each, tests first. Each leaves the app usable.

| Slice | What it adds | Shown by |
| --- | --- | --- |
| 1. Scan, offline (P3.1) | A Scan screen with one field for typing or a USB scanner; the 300 ms rule; a search for the barcode in the collection; "Add by hand" opens the form with the barcode filled in | Leading zeroes kept, double Enter, a scan while a dialog or another field has the focus, an 11-digit duplicate |
| 2. Music lookup (P3.2) | The switch to turn lookups on; the transport with its timeouts, spacing and rests; MusicBrainz and the Cover Art Archive; the cache | Saved answers: none, one, several, malformed, 429 and 503 with Retry-After, timeout, offline |
| 3. Check and save (P3.3) | The confirmation form, the choice between candidates, the duplicate question, and the choice of collection or wishlist. The window has no wishlist screen until P4.2, so it says where the item went | A late answer after another scan; edits kept; keyboard only |
| 4. Books (P3.2) | Open Library | Its answers, and what it is told of the app |
| 5. Keys | Moved to Phase 5 with Google Books (owner, 2026-12-26) | |
| 6. Film, TV and the rest (P3.2) | UPCitemdb (slice 6a). TMDB and Discogs moved to Phase 5 (owner, 2026-12-26) | Each service asked in its turn, its limits, and its answers |
| 7. Search by title (P3.3) | A title search when a barcode finds nothing | One, several and none for each type |
| 8. Batch queue (P3.4) | The queue and its statuses, kept across restarts; duplicates inside the batch; undo and redo | Quit and restart with work left; a queue imported from MyMediaScanner |
| 9. Batch save (P3.4) | Save all, with progress and Cancel; what succeeded and what didn't; history | Stopped at each point, and restarted: nothing saved twice |
| 10. Missing covers (P3.5) | For one item, and for all, with progress and Cancel | A cover the user chose or removed is left alone |
| 11. Evidence | The real-window checks, a small live test run by hand, the exit gate's table and the list of what is missing | The exit gate |

**Books changed on 2026-12-26,** after reading Google's current documentation. It says that a request for public data "must be accompanied by an identifier", a key or a token, while MyMediaScanner asks without one. Its [branding rules](https://developers.google.com/books/branding) want "powered by Google" beside the results and a link for each. So Google Books moves to the slice for keys, and slice 4 is Open Library alone. Open Library's Books API, which MyMediaScanner uses, is documented as "a legacy endpoint" that may go; its limit is one request a second, or three with a contact in the User-Agent (question 2 again).

TVDB, IGDB, TheAudioDB and fanart.tv are Phase 5; the camera is Phase 7; saving to TMDB is Phase 6. Until Phase 5, a game barcode gives only what UPCitemdb knows.

## Built

### Slice 1: scan, offline (2026-12-26)

Choices made while building it:

1. **Scan is a screen in the collection's place, not a dialog.** The forms open over it as dialogs, and the batch queue will need the room. Only an open library has it.
2. **The field has the focus after every answer,** and after the form it opens. A scanner is a keyboard: if a button had the focus, the next scan's Enter would press it. A click on another button of the window doesn't take the focus from the field; Tab does, and then the button keeps it, as keyboard users expect. Nothing listens for a scan anywhere else, so a scan with the focus elsewhere is only typing.
3. **On the Scan screen, Enter doesn't save a form;** only its button does. The next scan would otherwise type into the title and save it. Over the collection, Enter still saves the Add and Edit forms, so a scan made into one of those saves its digits as text. That is how they already worked, and it is left as it is.
4. **The field takes anything, and what it was given is checked on Enter.** MyMediaScanner drops every character but digits, X and T, so a web address with digits in it becomes a barcode. Here it is refused, and shown. Digits of any length are taken, as there, because EAN-8 and others have no type name.
5. **A check digit that doesn't fit gives a warning,** for EAN-13, UPC-A and ISBNs, and doesn't stop anything. MyMediaScanner doesn't check it. An 8-digit code isn't checked, because EAN-8 and UPC-E can't be told apart by length.
6. **One rule for the same barcode:** upper or lower case, dashes, spaces and leading zeroes don't matter. It is MyMediaScanner's rule inside a batch, used everywhere here. So an 11-digit scan, a UPC-A and the same code sent as an EAN-13 match. An ISBN-10 and its ISBN-13 don't.
7. **The wishlist is searched too, and named; Trash isn't.** MyMediaScanner's search finds both kinds of live item but doesn't say which.
8. **What is stored:** the normalised barcode, and MyMediaScanner's name for its type (`upcA`, `isbn13` and so on).
9. **The log says that a barcode was looked for and how many items have it,** never the barcode.

The search reads every live item, so that the rule is in one place (`scanner_domain::barcode::is_same`) and not also in SQL. On 100,000 items it took 36–38 ms in a release build on an M4 Pro (77–84 ms while SQLite sorted them first), on the background thread.

Shown by three domain tests of the rules and one of the stored names, two storage tests, 15 UI tests (among them scans into both open forms, a repeat at 299 ms and at 300 ms, a swapped library, and the keyboard alone at 160% in an 800 × 500 window) and `check_scan` in the real window. Fifteen mutations of the rules were each caught. The real-window script's other steps passed too, but for the window's place, which can't be checked while the display is asleep, as it was.

**Not tried:** a real USB scanner (question 6), and VoiceOver on this screen.

### Slice 2: music lookup (2026-12-26)

The owner's questions 1 and 2 weren't answered when it was built, so both take the cautious side: lookups are off until they are turned on, and a request names the app and its version (`RustyMediaScanner/0.1.0`) without an address. **No request has been made to a real service.** Everything below is shown on made-up answers.

What the services' documentation says, read on 2026-12-26 (the MusicBrainz API, its rate limits, search and examples, the Cover Art Archive API, and the data licence):

- One request a second on average, or every request gets a 503. `Retry-After` isn't mentioned. A User-Agent is needed, with "enough information" to reach the maintainers, so question 2 matters: MusicBrainz may refuse the name alone.
- The web service is free for non-commercial use. Titles, artists, labels, dates, barcodes and catalogue numbers are CC0. **Tags are CC BY-NC-SA.** MyMediaScanner stores them as genres when only the search answered. The full release is asked for without them, there and here, so that is rare.

Choices made while building it:

1. **Only what the library doesn't have is looked up,** and only if it may be music: not an ISBN or an IMDb ID. MyMediaScanner's screen looks first in the collection too.
2. **The switch is on the Scan screen,** with what is sent to whom under it. It is kept in `look_up_online`. Turning it on asks nothing before the next scan: only a scan leads to a request, never the library being read again, which looks for the last barcode once more.
3. **What was found is shown, and can't be used yet;** that is slice 3. The cover's address is found already, because it is part of the answer.
4. **MyMediaScanner's reading, field for field:** the same `extra_metadata`, byte for byte as worked out from its mapper, the same characters escaped in a search, the same ranking, and at most 5 choices. Its own unit tests' releases are the examples. It wasn't run to compare.
5. **Two differences.** If only the full release can't be had, the short answer is shown but not kept (it is kept for 7 days there). And `inc=artist-credits` is asked for in place of `artists`, which the documentation doesn't list for a release.
6. **A kept answer is MyMediaScanner's own row** (`MusicBrainzReleaseDto.toJson()`, checked against its generated code), so either app can read the other's. That settles the question about imported rows: a MusicBrainz row under 7 days old is used, one that can't be read is dropped, and another service's is neither used nor dropped, until an answer from MusicBrainz takes its place. As there, a kept answer has the archive's usual address for its cover, not the one found.
7. **A request waits for its turn, and gives up if nobody wants it any more:** another scan, leaving the screen, or turning lookups off. One that was sent can't be stopped, and its answer is dropped.
8. **429 and 503 rest the service** for as long as it says, between 1 second and 15 minutes, or 10 seconds if it doesn't say. Until then nobody asks it, and the screen says how long is left. MyMediaScanner sets a flag that nothing checks.
9. **One guard for everything that uses the network.** The covers' rules (HTTPS and public addresses only, at each redirect) moved to `scanner_integrations::net`, and both use it.
10. **The log has the service, the kind of answer, whether it was kept, and the time.** Never the barcode, a title or an address.

Shown by 21 tests of the new crate, 3 of the ranking, one of the cache and 11 in the app's, and by `check_scan` in the real window, with a kept answer and a proxy that isn't there in place of the network. The rules were tried by mutation: 27 were each caught, six of them only after a test was added or made stronger. Most tests were first seen failing because the code wasn't there, and not one by one, so the mutations are the better evidence.

**Not tried:** any real request, VoiceOver on the switch and the answers, and the real-window script's step for the window's place, which can't be checked while the display is asleep, as it was.

**To check at the first real request,** because the documentation doesn't settle it: that the name alone is accepted, whether a UPC-A sent as an EAN-13 (with a zero in front) is found, whether the score is a number or text (both are read), and that every redirect of the archive is HTTPS.

### Slice 3: check and save (2026-12-26)

Choices made while building it:

1. **An answer never opens anything or takes the focus.** The next scan may be half typed when it comes. It is shown on the Scan screen, with "Check and save", which opens the form with its own copy of what was found. So a late answer, a library read again or lookups turned off can't change what you typed there.
2. **Choosing one of several releases is a new request,** with the same turn, rest and stop as the first. If it fails, the list stays and it can be chosen again. **The choice isn't kept** for the next scan. MyMediaScanner keeps it for 7 days, so a wrong pick is all that a second scan shows. "None of these" is the "Add by hand" that is always there.
3. **What tells releases apart is never cut off:** year, format, country, label and catalogue number have their own lines. Only the title can be shortened.
4. **Collection or wishlist is chosen on the Scan screen,** as in MyMediaScanner, and stays for the next scan until the window closes. The save button names it, and the screen then says "is on your wishlist". A wishlist item has no date of acquiring. As the collection doesn't show it, the search and filters there stay as they were.
5. **The duplicate question is in the form, not over it.** The barcode has been looked for before the form opens, so only the title and year are left to ask about. "Add anyway" has already answered that. Neither Enter nor a scan answers the question, because Enter saves nothing on this screen, nor does the second press of a double-click on Save. If the title or year changes, it is asked again.
6. **The same title** means the same but for upper and lower case, in any alphabet, with the same year or none in both. MyMediaScanner compares with SQLite's `lower()`, which only knows A to Z, so it never finds a title with a capital Á. The wishlist is included, and Trash isn't.
7. **Everything found is saved,** also what the form doesn't show: the cover's address, the genres, the service, `extra_metadata` as it came, and the series. The form's fields are saved as you left them.
8. **The item, its series and their log entries are one transaction,** and the item has its series from the start. MyMediaScanner saves the item, then the series, then the item again. Its sync sends entries by time only, and no table it sends them to requires the series to be there first.
9. **A deleted series comes back with its own ID.** In MyMediaScanner the save fails there, after the item is already saved, because the service's ID for the series is still taken. This was found by reading its code, not by running it. A series that hasn't changed isn't written again.
10. **An item added by hand without a scan isn't checked for duplicates,** as in MyMediaScanner.

Shown by 6 new storage tests, one of the integrations crate and 12 in the app's, and by `check_scan` in the real window for one release, the wishlist and the question. All but one were seen failing for the right reason before the code was written. The other, that a failed save leaves no series behind, was checked by mutation. The rules were tried by mutation too: 19 were each caught, two of them only after a test was made stronger. Another survived because the code it broke wasn't needed, and that code is gone.

**Not tried:** any real request, VoiceOver on the choices and the question, and choosing between releases in the real window, which would need a service to answer. Its look was checked in a throwaway build.

**Left out:** the cover isn't shown in the form. It is shown in the collection, if covers are on.

### Slice 4: books (2026-12-26)

An ISBN is now looked up at Open Library, with the same switch, turn, rest, cache, check and save as music. Choices made while building it:

1. **One switch for all the services,** now called "Look up barcodes online". The text under it says which service is sent what. The text of slice 2 said that no ISBN is sent, but that switch was never in `main` or in a release, so nobody has agreed to it. **Once there is a release, a service added later must not rely on a switch that was turned on before it:** it asks again (question 1).
2. **Each barcode goes to one service, by its kind:** an ISBN to Open Library, an IMDb ID to nobody, and any other to MusicBrainz. MyMediaScanner asks more services in turn if the first has nothing; they come with the later slices.
3. **MyMediaScanner's reading, field for field,** checked against its mapper and generated code: the authors in the subtitle, the first four digits of the date as the year, the subjects as genres, the large cover or else the medium one, and `extra_metadata` with its keys in its order and its nulls. It wasn't run to compare.
4. **A kept answer is MyMediaScanner's own row** (`OpenLibraryBookDto.toJson()`). It is used only for a barcode that Open Library would be asked about. A kept Google Books answer isn't used or dropped, until Open Library's takes its place.
5. **An ISBN-10's x is sent in upper case.** MyMediaScanner sends it as it was scanned.
6. **A failure is shown as one.** MyMediaScanner takes any failure of Open Library to mean that it has no such book.
7. **One request in 1.1 seconds.** Open Library allows one a second to a program that gives no contact, and three to one that does (question 2). MyMediaScanner doesn't wait.

Shown by 5 tests of the integrations crate, one of the domain crate, three new ones in the app's and one made longer, and by `check_scan` in the real window with a kept book. Those of the crate and the app failed first, because the code wasn't there or nothing asked about an ISBN. The domain's replaced an older test and was tried by mutation. 19 mutations of the rules were each caught.

**Not tried:** any real request, and VoiceOver.

**To check at the first real request:** what Open Library answers for an ISBN it doesn't know (an empty object is expected), whether it finds an ISBN-10 under the name it was asked by, whether the page count is always a whole number, and that its covers and their redirects are HTTPS. Its documentation calls this Books API "a legacy endpoint" that may go; the search API is what it recommends.

### Slice 7: search by title, for music and books (2026-12-26)

Built before slices 5 and 6, because it needs no key. Choices made while building it:

1. **It is on the Scan screen, and only when a service has answered that it doesn't know the barcode.** MyMediaScanner has it there too, and also in its form for any item, which isn't built. It isn't offered if lookups are off, for an IMDb ID, or if the service couldn't be reached.
2. **You say whether it is music or a book,** and one service is asked. "Book" is chosen already after an ISBN. Without a type, MyMediaScanner asks TMDB, then MusicBrainz, then Google Books, and takes the first that has anything, so a book's title would mostly give a record.
3. **A scan typed into the title field is still a scan:** Enter on an ISBN, an IMDb ID or six digits or more. "1984" is a title, and the Search button always means one. A scan after half a title is searched for as it stands, and finds nothing.
4. **Nothing is kept for the next scan,** because a title is only a guess at what the barcode is of. MyMediaScanner keeps a music release for 7 days if it is the only one, or if it is the one chosen.
5. **All the words are looked for in the title, and in lower case.** MyMediaScanner's search has no brackets, so only the first word is tied to the title. In capitals, AND, OR and NOT are commands to MusicBrainz ("NOT FRAGILE").
6. **The service's order is kept,** as there, and at most 5 are offered. The only release comes with its tracks and cover, which it doesn't there.
7. **A book comes whole with the search,** so choosing it asks nobody. MyMediaScanner searches again, and takes the first book if the chosen one is gone.
8. **What is stored for a book is MyMediaScanner's:** the year of the first edition, the first publisher, ten subjects, and `extra_metadata` with the first ISBN of each length. **These may be of another edition than yours,** even another than the scanned ISBN, which the item keeps as its barcode.

Shown by 6 tests of the integrations crate and 6 in the app's, each seen failing first. 20 mutations of the rules were each caught, two of them only after a test was made stronger. The real-window script can't come this far, because only a service can say that it doesn't know a barcode; the screen was looked at in a throwaway build.

**Not tried:** any real request, and VoiceOver.

**To check at the first real request:** that the brackets find titles of several words, and that Open Library's search sends the fields it is asked for.

### Slice 8: the batch queue (2026-12-26)

Choices made while building it:

1. **The batch is on the Scan screen, behind a switch,** "Scan several into a batch". While it is off, the screen works as before, and says how many items wait. It is on by itself when a library that has unfinished work is opened.
2. **A scan is stored as soon as it is read,** as `notFound`, and what the library and the service say of it is filled in afterwards. MyMediaScanner queues an item only once it has its answer. The window doesn't close until the last scan is stored.
3. **Several matches wait for the user: question 4's default was taken,** because the owner hasn't answered it. To take the first instead is one line, in `Status::of`, and a request for the rest of that release.
4. **One lookup at a time, in the order of the scans.** If the service can't be reached, is busy or refuses, the others aren't sent: they say why, and "Look up" asks about them again, after looking for them in the library as for a new scan. Nothing is asked by itself after a restart.
5. **A duplicate is asked about only once it is kept.** Until then its barcode goes nowhere. "Keep" then leads on to what is known of it; MyMediaScanner calls it confirmed even if nothing is.
6. **What a service answers isn't a step to undo;** what the user does is: a scan, "Keep", a choice and "Remove". Undo and redo keep an answer that came in between. They have buttons and no shortcut, because Cmd+Z belongs to the field that has the focus.
7. **The rows and their JSON are MyMediaScanner's.** The series, and what tells releases apart (country, label and catalogue number), come after its own keys, and its reader passes over those. A row is written only where its item changed, so that keys this app doesn't know stay. The other details of an offered release (its track count, for example) aren't kept: they only serve to rank it.
8. **A confirmed item without details reads as not found.** MyMediaScanner can hold one, and never saves it.
9. **Whether a duplicate is of the library or of the batch isn't stored,** there or here. "Already in the batch" is worked out; otherwise it says "Already in your library, or scanned twice".
10. **Matches from a service that this app can't ask** (Discogs, say, in an imported batch) are counted but can't be chosen.
11. **The newest fifty are drawn, and more when asked for.** Each item that is drawn costs time in every frame: all 500 took 17 ms, and 50 take 1.2. A scan takes as long with 1,000 items as with 50 (about 27 ms with its thirteen digits, in a release build without a window).

The choice between the collection and the wishlist isn't in the batch: there is no column for it. Slice 9 asks when the batch is saved. **Until then a batch can't be saved,** and the screen says so. Nor can an item that nobody knows be filled in or searched for by title: it can only be removed, as in MyMediaScanner.

If the batch can't be stored as the window closes, the window stays and shows the Scan screen with the reason.

Shown by 7 tests of the domain crate, 12 of the storage crate and 18 in the app's, and by `check_batch` in the real window, which goes on with the batch in a second run. Most failed first. Five were written with or after the code (a batch that can't be read, a confirmed item without details, an answer after a restart, what is no longer wanted, and the services' names); all but the last were then tried by mutation. 36 mutations of the rules were tried: 24 were caught at once and 9 after a test was made stronger. Of the other three, one only repeats a search, one was a check that wasn't needed and has gone, and one (whether the answer's line is a status or an alert) is seen only by the real-window script. A last review found that a choice could be sent with lookups off if its button were pressed all the same, and that "Look up" didn't look in the library first; each now has a test that failed before.

**Not tried:** any real request, a real USB scanner, VoiceOver, and a batch written by a running MyMediaScanner. The committed snapshots have three queue items, none with JSON, so the JSON in the tests is written from its mapper's source and its own tests.

### Slice 9: saving a batch (2026-12-26)

Choices made while building it:

1. **An item is saved in one transaction with everything about it:** the item, its series, their `sync_log` entries, and the batch row's status `saved`. So whatever stops the app, an item is either in the library and marked, or neither. MyMediaScanner stores the marks once the whole save is over, so if it is stopped before that, the next save adds the same items again. (This was found by reading its code, not by running it.)
2. **What is saved stays so.** The batch in memory is written whole, so an older copy could reach the database after a save. `batches::store` therefore never changes or deletes a row that is `saved`, and `batches::save` looks at the stored row, not at the copy. Undo and redo forget their steps about a saved item; the others keep theirs.
3. **One writer, in turns** (`Batch::go_on`): end a discarded batch, else store what changed, else save the next item, else end a batch that is all saved. Items are saved one at a time, so "Stop" and closing the window wait for one item, not for the batch.
4. **The library is looked in again before each item is saved,** by barcode, and by title and year. What is there by now becomes a duplicate, with no question in between; "Keep" and another save add it all the same. MyMediaScanner asks about each before it saves any, and one "no" cancels the whole save. Of two items in a batch with the same title and year, the second waits in this way, because the first is in the library by then; they may be two editions. That something was kept isn't stored, so after a restart it is checked once more.
5. **A failure stops the save** and names the item. That stays on the screen while more is scanned, until the next save or the next batch. The ones before it are saved, the others wait. A full disk or a damaged file would fail for the rest too.
6. **The button says where the items go** ("Save 2 items to your wishlist"). It follows "Save to", the same two buttons as for a single scan, and one choice holds for the whole save. MyMediaScanner saves a batch as owned whatever was chosen.
7. **A batch ends when all of it is saved,** or when it is discarded, which asks first. MyMediaScanner ends one only as "Save all" runs, so one whose leftovers were removed afterwards stays open there. If the app is stopped between the last item and the end, the end is made up for at the next start.
8. **A scan is never lost to the end of a batch.** One that comes while a save runs joins the batch; one that comes while it ends, or right after "Discard the batch", begins the next.
9. **What is written is what MyMediaScanner writes:** "Unknown" for a missing title, and the row's own barcode type.
10. **The history is read-only,** twenty batches at a time. How many were saved is counted from the items, because MyMediaScanner calls some batches completed that weren't all saved (the committed snapshot has one). A status that this app doesn't know is shown as it is.

MyMediaScanner can also save one row by itself; slice 11 added that here. An item that nobody knows can still only be removed. To fill it in by hand, scan it with the batch switched off.

If the batch can't be stored during a save, the save stops after the item in hand and says how far it came.

Shown by 2 new tests of the domain crate, 7 of the storage crate and 15 in the app's, and by `check_batch` in the real window, whose second run now saves, discards and reads the history. They were written first, except the few that the mutations led to. Among them, a save is stopped, and the window closed, at each item in turn, and a scan comes at each step of a batch's end; then the items and their log entries are counted.

39 mutations of the rules were tried: 31 were caught at once and 5 after a test was added. The other 3 showed code that wasn't needed, which has gone. They also led to two faults: when the batch couldn't be stored during a save, nothing said what had been saved, and the collection didn't show it; and a batch that was all saved came back as unfinished work. Reading the code again showed a third: a scan right after "Discard the batch" could be lost with it. A last review found that the button didn't say where the items go, and that the next scan took the report of a failure away. Each now has a test that failed before.

**Not tried:** a batch with real answers, a real USB scanner, VoiceOver, a save that is cut off by a power failure (the tests stop the app's own work at each step, and make each write fail in turn), and a batch saved here and then opened in MyMediaScanner.

### Slice 10: missing covers (2026-12-26)

Choices made while building it:

1. **The service follows the item's type, not the shape of its barcode,** because a film's barcode looks like an album's. So music and books can be looked for now. Films, TV and games are counted, and wait for their services in Phase 5. MyMediaScanner sends any barcode to the services for its shape.
2. **An address is never made up.** For a release from MusicBrainz, MyMediaScanner stores the address where a cover would be, whether there is one or not, and so does this app when it saves a scan (slice 2). As an answer to "is there a cover?" that would always be yes. So looking for one takes only an address that the Cover Art Archive or Open Library listed.
3. **The release it was saved from comes first.** `extra_metadata` has its MusicBrainz ID, so the archive is asked about that very release, or its group, and no search can pick another edition.
4. **Otherwise the release with its barcode, then the only one with its title.** With several for one barcode, one is taken only if it is clearly the likeliest, by the rule for a scan (slice 2). A search finds titles that are merely like it, so the title must be the same, and the artist or author too where both are known. MyMediaScanner takes any single answer. Several with the title count as none; there is no choosing between them here.
5. **Nothing of an item that was added by hand but its title is sent,** because its barcode is made up.
6. **A cover is written only where there still is none.** That condition is in the `UPDATE` itself, so one that came meanwhile stays. Neither app lets the user choose or remove a cover, so there is no such choice yet to preserve. If one is added, a removed cover must be told apart from a missing one, and the schema has no place for that.
7. **Trouble isn't "not found".** If a service can't be reached, is busy or refuses, looking stops, says why, and says how many weren't asked about. Those come first the next time, for as long as the app is open. An answer that can't be read concerns one item, and the others go on. MyMediaScanner counts all of these as not found.
8. **It has the switch of the Scan screen,** in the dialog too, and nothing is sent before a button is pressed. The text says what is sent. The check is where the search starts, not only in the button, and turning lookups off ends one that is running.
9. **It goes on when the dialog is closed.** Four requests for one album can take some seconds, so a large collection takes minutes. The collection is read again once, at the end.
10. **The wishlist is included,** as in MyMediaScanner.

An item whose stored address leads to nothing has a cover as far as this is concerned, as in MyMediaScanner. The Cover Art Archive was already asked for its listing when such an item was saved here, so asking again would seldom help.

**Shown by** tests on made-up answers and temporary libraries: what may be asked for each type and barcode; the release's own cover, then the barcode, then the title; trouble told apart from "none"; a cover that came meanwhile kept; one log entry for each cover written; nothing asked while lookups are off, even past the button; the order after trouble; Stop, a closed dialog, lookups turned off and another library opened, each in the middle of a search; one item from its details; and a log without titles, barcodes or addresses. Of 26 deliberate faults, 19 were caught at once, five after a test was added, and two showed code that wasn't needed, which is gone. `check.py` looks for covers in the real window without a network, and nothing changes. Its last full run passed but for the window's place, which can't be checked while the display is asleep.

**Not tried:** any real request, so how often a cover is found for a real collection isn't known.

### Slice 6a: UPCitemdb (2026-12-26)

The part of slice 6 that needs no key. TMDB and Discogs waited for question 3, and are now in Phase 5.

**What its documentation says** (read on 2026-12-26; the service itself wasn't asked): the trial plan needs no key and no sign-up. It allows 100 requests a day and 6 a minute, counted for each internet address. Asking while it refuses makes it refuse for longer. Its terms allow use "solely for Customer's operations", and don't mention apps that are given to others, keeping answers, naming the source, or the pictures. That is question 8.

Choices made while building it:

1. **It is asked last, and only if the service before it doesn't know the barcode:** after MusicBrainz, or after Open Library for an ISBN. It isn't asked about an IMDb ID, which is on nothing that a shop sells; MyMediaScanner does ask.
2. **Trouble isn't "doesn't know it".** If MusicBrainz can't be reached, UPCitemdb isn't asked: a shop's name for an album would be kept for seven days in place of its details. MyMediaScanner goes on in both cases.
3. **If UPCitemdb is the one in trouble, both are said,** and the title can still be searched for. With 100 requests a day that will happen, and it must leave things no worse than without it.
4. **One request every ten seconds.** A 429 is obeyed for as long as it says, up to a day, or for 15 minutes if it doesn't say. If it says that the day's requests are used up, but not for how long, that is a day. All that is forgotten when the app quits, so it is asked once more after a restart. A 400 means that the number can't be a barcode, so it counts as "doesn't know it".
5. **In a batch it comes after everything else that waits,** so that it doesn't hold up the music. "Look up" goes on with the service that failed, and doesn't ask the one before again.
6. **MyMediaScanner's reading, field for field:** the shop's title as it is, the brand as the publisher, the kind of thing guessed from the category, and a kept answer in its form. It wasn't run to compare. **Two differences:** a UPC-A is recognised among several answers (there it never is, because UPCitemdb gives 13 digits), and the first picture with an HTTPS address is taken as the cover, because no other is ever fetched.
7. **In a batch, what it finds is ready to save,** as in MyMediaScanner, even if it isn't known what kind of thing it is. The row shows the shop's title first.
8. **Its search by title isn't used.** It allows 40 a day, and finds shops' names.
9. **The switch is the same,** and the text under it now says that a barcode can go on to UPCitemdb. The Covers dialog says that a cover may come from a shop's website. The switch has never been in a release, so nobody has agreed to less (slice 4, item 1).

**Shown by** tests on made-up answers: the order for each kind of barcode; the next service asked only after "doesn't know it"; both services named, and the title search there, when UPCitemdb is in trouble; its spacing and its rests; its answer read, kept in MyMediaScanner's form, found again and saved; lookups turned off between the two; a batch that asks it last, goes on where it failed, and doesn't ask about an item that isn't kept after all; and a log without barcodes or titles. Of 20 deliberate faults, 17 were caught at once and three after a test was added. `check.py` passed but for the window's place, which can't be checked while the display is asleep.

**Not tried:** any real request. So it isn't known whether the guess from the category fits what it sends (its documentation has no example), whether it says how long to wait (one page says so, another doesn't), or whether it answers without `Accept: application/json`, which its examples send and this app doesn't.

### Slice 11: evidence (2026-12-26)

The exit gate's table, and the list of what is missing, are in the [plan](../IMPLEMENTATION_PLAN.md), under Phase 3. Comparing the screens for it showed two gaps in the batch, which are closed:

1. **Each item that is ready has its own "Save".** It goes where "Save to" says, and is checked and written as in slice 9. A save under way isn't stored, so after a restart nothing is saved until it is asked for again.
2. **Undo and Redo work with their usual keys and from the menu bar.** The scan field has the focus, so what is being typed there comes first; once it has nothing to take back, they are the batch's. They do nothing while a batch is being saved, as their buttons do.

**Shown by** three window tests. Of seven deliberate faults, five were caught at once. One showed code that wasn't needed, because Kit already passes on what the field can't take back, and one a gap in a test.

### The first real requests (2026-12-26)

The owner's answers to questions 1 and 2 allowed them. `crates/integrations/tests/live.rs` asks each service a few times, through the app's own code. It is ignored unless it is asked for:

```sh
cargo test -p scanner-integrations --test live -- --ignored --nocapture
```

**MusicBrainz:**

- **The app's name alone is accepted.**
- It was overloaded, and refused about half of all requests with 503 and "Retry-After: 1", curl's as well as the app's (`x-ratelimit-zone: global`). The app gave up at the first of them. Now a 503 is asked again up to three times, if the service asks for a rest of no more than five seconds. A 429 isn't, because it means that the app asked too often. MyMediaScanner doesn't ask again. With this, the whole check passed where all four attempts before had failed; two later runs were each refused four times in a row at one step, which the app reports as busy.
- A UPC-A is found as it is printed, and as an EAN-13. The score is a number. The brackets find titles of several words.

**The Cover Art Archive:** some releases' addresses begin with `http://`, others with `https://`. They are kept as they come, as in MyMediaScanner, and shown over HTTPS only, as before. A cover arrived.

**Open Library:** an unknown ISBN gives an empty object, as expected. An ISBN-10 is found under the name it was asked by. The search sends the fields it is asked for. Some records are wrong: an ISBN made up for the check belonged to one. A well-known book came with over a hundred subjects, and all of them become genres when it is looked up by ISBN, as in MyMediaScanner; a title search takes ten.

**UPCitemdb** answers without a key, and without an `Accept` header. A film came as "Media > DVDs & Videos" and an album as "Media > Music & Sound Recordings > Music CDs", so the type is guessed right for these. One film of two wasn't known. A description can be a shop's advertisement.

**Still not known:** how long UPCitemdb asks to wait, because it wasn't asked often enough to refuse; whether a real MusicBrainz release that was kept is read back, because this album always gave several, and only a single answer is kept; the search for missing covers; and how often covers are found for a real collection.

## For the owner to decide

**Decided on 2026-12-26:**

- **1:** lookups stay off until they are turned on, with one switch for all services.
- **2:** requests name the app and its version only, without the repository's address. This replaces decision 6.
- **3, 7, 9 and 10:** keys, Google Books, TMDB and Discogs move to Phase 5, with the other services that need keys. The questions about their terms go with them.
- **8:** UPCitemdb stays without a key for now, and is decided again before a release.

**Decided on 2026-12-27:**

- **6:** Phase 3 is closed without a real USB scanner having been tried. It is still worth trying when there is one.

**Not answered:** 4, whose proposal is built, and 5, whose proposal was followed: the audited commit is still the one that is ported. The questions as they were asked:

Slices 1 to 4, 6a and 7 to 10 were built without them; slice 2 took the cautious side of the first two, and slice 8 the proposal of the fourth.

1. **Lookups off until turned on** (decision 1), as for covers? MyMediaScanner always looks up. And one switch for all the services, or one for each? Slice 4 has one, and slice 10 shows it in the Covers dialog too, where turning it on also turns on the lookups for a scan. It is still called "Look up barcodes online", though a title or a MusicBrainz ID may be sent, as the text under it says. Before slice 2.
2. **The repository's address in requests** (decision 6)? The repository is public, but its address contains the owner's account name. The alternative is the app's name alone, which MusicBrainz may slow down or refuse. Before slice 2.
3. **The login keychain now** (decision 3), or no source that needs a key until Phase 9? Before slice 5.
4. **Several matches in a batch.** MyMediaScanner takes the first. Proposed: queue it for review, as P3.4 asks, because the first can be the wrong edition. It means more to go through afterwards. Slice 8 does that until it is decided.
5. **Which MyMediaScanner to follow.** It has 58 commits since the audit. One of them (`ea61c07`) gives TMDB titles their genres, which slice 6 would want. Proposed: keep the audited commit, and look at the later changes to each part as its slice starts.
6. **A USB scanner to test with.** The exit gate needs one real scanner tried by hand.
7. **Google Books only with a key.** Its documentation asks for one, and for "powered by Google" and a link beside the results. Proposed, and how the slices above are now ordered: Open Library alone in slice 4, and Google Books in slice 5. The alternative is to ask without a key, as MyMediaScanner does. Before slice 5.
8. **UPCitemdb without a key?** Its trial plan is meant for trying it out, and its terms don't say whether an app that is given to others may use it. It is a company, and gets the barcodes that MusicBrainz and Open Library don't know. The covers it names are on shops' own websites, which are contacted when covers are shown. If you have already turned lookups on in your own library, it is included from then on, without asking again. Without it, those find nothing until there are keys. Built in slice 6a, and easy to take out. Before a release.
9. **TMDB's terms** (read 2026-12-26). They ask for three things:
   - its logo, and a notice that it doesn't endorse the app, in an "About" or "Credits" place. This app has none yet;
   - no commercial use without an agreement;
   - nothing from it cached for longer than six months. The library keeps a title, a description and a cover's address for good, as MyMediaScanner's does. The terms don't say whether that counts as caching.

   Is TMDB wanted on these terms, and may what is saved from it stay? Before TMDB in slice 6.
10. **Discogs' terms.** Its documentation and terms refuse to be read automatically (2026-12-26), so its limits, how a key is sent and what may be kept aren't known here. They have to be read by the owner in a browser, and what they say put here. Before Discogs in slice 6.

## Open

- What TMDB's documentation says for slice 6 (read 2026-12-26): a key can be sent as a Bearer token, which keeps it out of the address. The limit is about 40 requests a second, and 429 is to be respected; whether it says for how long isn't stated. A wrong key gives 401. What a search for an unknown IMDb ID gives isn't stated.

- Each service's current terms, limits and addresses are checked when its slice starts, not taken from MyMediaScanner. In particular, UPCitemdb is asked at its trial address there, even with a key.
