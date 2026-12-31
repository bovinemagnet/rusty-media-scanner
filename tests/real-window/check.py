#!/usr/bin/env python3
"""Drives the real desktop window through GPUI Kit's driver and checks each reply.

Builds the debug app with `--features driver`, runs it with GPUI_KIT_DRIVER=stdin and sends one
command per step. The driver runs the real platform window and renderer in the background, dispatches
input through GPUI itself (not macOS events) and reads the accessibility facts each element writes;
it does not take focus or move the pointer. macOS keyboard delivery, the OS input method, the system
clipboard and VoiceOver stay manual checks.

Usage: python3 tests/real-window/check.py [screenshot directory]
"""
import hashlib
import json
import os
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SHOTS = Path(sys.argv[1]) if len(sys.argv) > 1 else None

# (command, expectation). An expectation is a dict of fields the first found element must have,
# or None to require only {"ok": true}.
STEPS = [
    ("wait 1500", None),
    ("find id:collection-status", {"role": "status", "label": "10000 items"}),
    ("key secondary-f", None),
    ("find id:search", {"role": "textinput", "label": "Search collection", "focused": True}),
    ("type 千", None),
    ("wait 600", None),
    ("find id:collection-status", {"label": "1250 items"}),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "千と千尋の神隠し"}),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "千と千尋の神隠し · edition 00002"}),
    ("key f1", None),
    ("wait 300", None),
    ("find id:help-title", {"value": "Welcome to the desktop preview"}),
    ("key escape", None),
    ("wait 600", None),
    ("key secondary-f", None),
    ("find id:search", {"value": "千", "focused": True}),
    # System clipboard: paste what macOS holds, then copy text back out (checked after the run).
    ("key secondary-a", None),
    ("key secondary-v", None),
    ("wait 300", None),
    ("find id:search", {"value": "pasted-from-macos-é"}),
    ("key secondary-a", None),
    ("key backspace", None),
    ("type copied-from-app-ö", None),
    ("key secondary-a", None),
    ("key secondary-c", None),
    ("click id:clear-search", None),
    ("wait 600", None),
    ("find id:collection-status", {"label": "10000 items"}),
    # The grid: the same items, worked with the arrow keys.
    ("click id:view-grid", None),
    ("wait 300", None),
    ("click id:search", None),
    ("key down", None),
    ("key right", None),
    ("wait 300", None),
    ("find id:grid", {"role": "listbox", "label": "Collection", "focused": True}),
    ("find id:detail-title", {"value": "Arrival"}),
    ("find label:\"Kind of Blue, Music, 1959, Rated 0.0\"", {"role": "listboxoption", "visible": True}),
    ("screenshot {shots}/grid.png", None),
    # The wheel scrolls it: the first card is no longer drawn, so nothing is found.
    ("scroll id:grid 0 -4000", None),
    ("wait 300", None),
    ("find label:\"Kind of Blue, Music, 1959, Rated 0.0\"", {"visible": None}),
    ("click id:view-table", None),
    ("wait 300", None),
    ("find id:table", {"role": "grid", "focused": True}),
    ("find id:detail-title", {"value": "Arrival"}),
    ("click id:stress-mode", None),
    ("wait 4000", None),
    ("find id:collection-status", {"label": "100000 items"}),
    ("screenshot {shots}/stress.png", None),
    # Scroll far into the 100,000 rows; the window must keep rendering and answering.
    ("scroll id:table 0 -400000", None),
    ("wait 500", None),
    ("scroll id:table 0 -400000", None),
    ("wait 500", None),
    ("find id:collection-status", {"label": "100000 items"}),
    ("screenshot {shots}/stress-scrolled.png", None),
    ("click id:stress-mode", None),
    ("wait 2000", None),
    ("find id:collection-status", {"label": "10000 items"}),
    ("click id:add-item", None),
    ("wait 400", None),
    ("find id:add-title", {"role": "textinput", "label": "Title", "focused": True}),
    ("key enter", None),
    ("wait 300", None),
    ("find id:add-error", {"role": "alert", "label": "Enter a title."}),
    ("type Test Pressing", None),
    ("key tab", None),
    ("find id:add-barcode", {"label": "Barcode", "focused": True}),
    ("type 9780141036144", None),
    ("key enter", None),
    ("wait 1500", None),
    ("find id:collection-status", {"label": "10001 items"}),
    ("find id:detail-title", {"value": "Test Pressing"}),
    ("find id:detail-meta", {"value": "Book · Demo entry"}),
    ("screenshot {shots}/added.png", None),
    # Text size at Flutter's maximum (1.6): the window must stay usable.
    # Let each click re-render before the next, as the sidebar's layout changes with the text size.
    *[step for _ in range(6) for step in (("click id:text-larger", None), ("wait 200", None))],
    ("wait 300", None),
    ("find id:text-size", {"label": "Text size 160%"}),
    ("find id:add-item", {"visible": True}),
    ("screenshot {shots}/text-160.png", None),
    ("quit", None),
]


# A real library: a temporary import of the fixture, changed from the window.
LIBRARY_STEPS = [
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("click id:search", None),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "Fixture Legacy DVD"}),
    ("key delete", None),
    ("wait 400", None),
    ("find id:delete-title", {"value": "Delete item?"}),
    ("screenshot {shots}/delete.png", None),
    # Enter presses the button that has the focus: Cancel first, then Delete.
    ("find id:delete-cancel", {"focused": True}),
    ("key enter", None),
    ("wait 800", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("key delete", None),
    ("wait 400", None),
    ("key tab", None),
    ("find id:delete-confirm", {"focused": True}),
    ("key enter", None),
    ("wait 800", None),
    ("find id:collection-status", {"label": "5 items"}),
    ("find id:table", {"focused": True}),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "Fixture Game"}),
    ("click id:delete-item", None),
    ("wait 400", None),
    ("click id:delete-confirm", None),
    ("wait 800", None),
    ("find id:collection-status", {"label": "4 items"}),
    ("click id:open-trash", None),
    ("wait 400", None),
    ("screenshot {shots}/trash.png", None),
    ("click label:\"Restore Fixture Legacy DVD\"", None),
    ("wait 800", None),
    ("find id:collection-status", {"label": "5 items"}),
    ("key escape", None),
    ("wait 600", None),
    ("click id:search", None),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "Fixture Legacy DVD"}),
    ("click id:edit-item", None),
    ("wait 600", None),
    ("find id:form-title", {"role": "textinput", "label": "Title", "value": "Fixture Legacy DVD", "focused": True}),
    ("key secondary-a", None),
    ("type Edited in the window", None),
    ("key enter", None),
    ("wait 1200", None),
    ("find id:form-title", {"visible": None}),
    ("find id:detail-title", {"value": "Edited in the window"}),
    ("find id:table", {"focused": True}),
    ("click id:add-item", None),
    ("wait 600", None),
    ("key enter", None),
    ("wait 300", None),
    ("find id:form-error", {"role": "alert", "label": "Enter a title."}),
    ("type Solaris", None),
    ("click id:form-type-0", None),
    ("wait 200", None),
    ("click id:form-format-choice-1", None),
    ("wait 200", None),
    ("click id:form-resolution-1", None),
    ("wait 200", None),
    ("find id:form-format", {"label": "Format", "value": "Blu-ray"}),
    ("find label:Description", {"role": "multilinetextinput"}),
    ("screenshot {shots}/add-by-hand.png", None),
    ("click id:form-save", None),
    ("wait 1200", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("find id:detail-title", {"value": "Solaris"}),
    ("find id:detail-Format", {"value": "Blu-ray"}),
    ("click id:rate-3", None),
    ("wait 800", None),
    ("find id:detail-rating", {"value": "4.0"}),
    ("find id:rate-3", {"role": "button", "label": "Rate 4 stars"}),
    ("screenshot {shots}/rated.png", None),
    # What an imported item belongs to.
    ("click id:search", None),
    ("type Café", None),
    ("wait 600", None),
    ("find id:collection-status", {"label": "1 item"}),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-Tags", {"value": "favourite ⭐"}),
    ("find id:detail-Location", {"value": "Fixture Living Room 🛋 › Fixture Shelf A"}),
    ("find id:detail-Series", {"value": "Fixture Saga, 1 of 3"}),
    ("screenshot {shots}/organised.png", None),
    ("scroll id:detail-panel 0 -500", None),
    ("wait 300", None),
    ("find id:detail-Condition", {"value": "Near Mint", "visible": True}),
    ("screenshot {shots}/lent.png", None),
    # Its tags, at the size of CI's display.
    ("resize 1024 700", None),
    ("wait 400", None),
    ("scroll id:detail-panel 0 900", None),
    ("wait 300", None),
    ("click id:edit-tags", None),
    ("wait 600", None),
    ("find id:new-tag", {"focused": True}),
    ("find id:tag-on-tag-fav", {"role": "button", "label": "favourite ⭐, on 2 items", "checked": True}),
    ("find id:tag-on-tag-watch", {"label": "to-watch, on 1 item", "checked": False}),
    ("type Gift for Zoë", None),
    ("key enter", None),
    ("wait 800", None),
    ("find id:new-tag", {"value": "", "focused": True}),
    ("click id:tag-on-tag-watch", None),
    ("wait 800", None),
    ("find id:tag-on-tag-watch", {"checked": True}),
    ("click id:tag-on-tag-fav", None),
    ("wait 800", None),
    ("screenshot {shots}/tags.png", None),
    ("click id:tag-delete-tag-watch", None),
    ("wait 300", None),
    ("find id:tag-question", {"role": "alert", "label": "Delete “to-watch”? It is taken off 2 items."}),
    ("screenshot {shots}/tag-question.png", None),
    ("click id:tag-keep", None),
    ("wait 300", None),
    ("click id:tags-done", None),
    ("wait 600", None),
    ("find id:detail-Tags", {"value": "Gift for Zoë, to-watch"}),
    # Its shelves. The game that was on this one is in the trash.
    ("click id:edit-shelves", None),
    ("wait 600", None),
    ("find id:new-shelf", {"focused": True}),
    ("find id:shelf-on-shelf-main", {"role": "button", "label": "Fixture Shelf ✨, has 1 item", "checked": True}),
    ("type Hall, top", None),
    ("key enter", None),
    ("wait 800", None),
    ("find id:new-shelf", {"value": "", "focused": True}),
    ("screenshot {shots}/shelves.png", None),
    ("click id:shelf-on-shelf-main", None),
    ("wait 800", None),
    ("find id:shelf-on-shelf-main", {"label": "Fixture Shelf ✨, has 0 items", "checked": False}),
    ("click id:shelves-done", None),
    ("wait 600", None),
    ("find id:detail-Shelves", {"value": "Hall, top"}),
    ("quit", None),
]
# The app started again on the same folder.
REOPENED_STEPS = [
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("click id:search", None),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "Solaris"}),
    ("find id:detail-rating", {"value": "4.0"}),
    ("key down", None),
    ("wait 300", None),
    ("find id:detail-title", {"value": "Edited in the window"}),
    ("click id:open-trash", None),
    ("wait 400", None),
    ("find label:\"Restore Fixture Game\"", {"role": "button", "visible": True}),
    ("find label:\"Restore Fixture Legacy DVD\"", {"visible": None}),
    ("quit", None),
]


# The Scan screen, worked as a USB scanner would: keys and Enter, one code after another.
BATCH_STEPS = [
    ("wait 1500", None),
    # As small as CI's display, where the first scan is below the edge.
    ("resize 1024 700", None),
    ("wait 400", None),
    ("click id:open-scan", None),
    ("wait 300", None),
    ("click id:look-up-online", None),
    ("wait 300", None),
    ("find id:batch-mode", {"role": "switch", "checked": False}),
    ("click id:batch-mode", None),
    ("wait 300", None),
    ("find id:batch-status", {"role": "status", "label": "Nothing is in the batch yet."}),
    ("find id:scan-field", {"focused": True}),
    ("type 9780141036137", None),
    ("key enter", None),
    ("type 5012345678900", None),
    ("key enter", None),
    ("type 0000000000024", None),
    ("key enter", None),
    ("wait 1500", None),
    ("find id:scan-answer", {"role": "status", "label": "0000000000024 was added to the batch."}),
    ("find id:scan-field", {"value": "", "focused": True}),
    ("find id:batch-item-0", {"label": "Made-up Book · A Writer · 1979 · A Press · 9780141036137 · Ready to save"}),
    ("find id:batch-item-1", {"label": "5012345678900 · Already in your library, or scanned twice"}),
    ("find id:batch-item-2", {"label": "0000000000024 · MusicBrainz couldn't be reached. Check the internet connection, then look it up again."}),
    ("screenshot {shots}/batch.png", None),
    ("scroll id:batch-status 0 -400", None),
    ("wait 300", None),
    ("click id:batch-remove-0", None),
    ("wait 400", None),
    ("find id:batch-status", {"label": "2 in the batch: 1 duplicate, 1 without details."}),
    ("scroll id:batch-item-0 0 400", None),
    ("wait 300", None),
    ("click id:batch-undo", None),
    ("wait 400", None),
    ("find id:batch-status", {"label": "3 in the batch: 1 ready to save, 1 duplicate, 1 without details."}),
    ("find id:scan-field", {"focused": True}),
    ("quit", None),
]

# The Shelves screen, with four items on "Hall": moved by keys, by dragging and by a button.
SHELF_STEPS = [
    ("wait 1500", None),
    ("resize 1024 700", None),
    ("wait 400", None),
    ("click id:open-shelves", None),
    ("wait 600", None),
    ("find id:main-title", {"value": "Shelves"}),
    ("click id:shelf-hall", None),
    ("wait 600", None),
    ("find id:shelf-hall", {"label": "Hall, 4 items", "checked": True}),
    ("find id:shelf-about", {"value": "By the door"}),
    ("find id:shelf-item-1", {"label": "Fixture Series 📺 · TV · Wishlist", "visible": True}),
    ("click id:shelf-item-0", None),
    ("wait 300", None),
    ("find id:shelf-items", {"focused": True}),
    ("key alt-down", None),
    ("key alt-down", None),
    ("wait 600", None),
    ("find id:shelf-item-2", {"label": "Fixture Novel — Ñandú · Book", "selected": True}),
    ("screenshot {shots}/shelves-screen.png", None),
    ("drag id:shelf-item-3 to id:shelf-item-0", None),
    ("wait 600", None),
    ("find id:shelf-item-0", {"label": "Fixture Film 千と千尋 Café · Film · 2001", "selected": True}),
    ("click id:item-down", None),
    ("wait 600", None),
    ("find id:shelf-item-1", {"label": "Fixture Film 千と千尋 Café · Film · 2001", "selected": True}),
    ("click id:make-shelf", None),
    ("wait 600", None),
    ("find id:shelf-name", {"focused": True}),
    ("type Attic, left", None),
    ("screenshot {shots}/shelf-new.png", None),
    ("key enter", None),
    ("wait 1000", None),
    ("find id:shelf-title", {"value": "Attic, left"}),
    ("find id:shelf-empty", {"visible": True}),
    ("click id:rename-shelf", None),
    ("wait 600", None),
    ("key secondary-a", None),
    ("type Attic, right", None),
    ("click id:shelf-save", None),
    ("wait 1000", None),
    ("find id:shelf-title", {"value": "Attic, right"}),
    ("click id:delete-shelf", None),
    ("wait 600", None),
    ("find id:delete-shelf-text", {"value": "“Attic, right” will be removed. The items on it will not be deleted."}),
    ("click id:delete-shelf-confirm", None),
    ("wait 1000", None),
    ("find id:shelf-title", {"value": "Fixture Shelf ✨"}),
    ("quit", None),
]
SHELF_AGAIN_STEPS = [
    ("wait 1500", None),
    ("click id:open-shelves", None),
    ("wait 600", None),
    ("click id:shelf-hall", None),
    ("wait 600", None),
    ("find id:shelf-item-0", {"label": "Fixture Series 📺 · TV · Wishlist"}),
    ("find id:shelf-item-1", {"label": "Fixture Film 千と千尋 Café · Film · 2001"}),
    ("find id:shelf-item-3", {"label": "Fixture Novel — Ñandú · Book"}),
    ("click id:shelf-item-1", None),
    ("wait 300", None),
    ("click id:item-show", None),
    ("wait 800", None),
    ("find id:main-title", {"value": "Your collection"}),
    ("find id:detail-title", {"value": "Fixture Film 千と千尋 Café"}),
    ("find id:detail-Shelves", {"value": "Fixture Shelf ✨, Hall"}),
    ("click id:open-shelves", None),
    ("wait 600", None),
    ("click id:toggle-theme", None),
    ("wait 300", None),
    ("click label:Light", None),
    ("wait 300", None),
    ("click id:shelf-item-1", None),
    ("wait 300", None),
    ("screenshot {shots}/shelves-light.png", None),
    ("quit", None),
]

LOCATION_STEPS = [
    ("wait 1500", None),
    ("resize 1024 700", None),
    ("wait 400", None),
    ("click id:open-locations", None),
    ("wait 600", None),
    ("find id:main-title", {"value": "Locations"}),
    ("find id:place-0", {"label": "Fixture Living Room 🛋, 0 items", "visible": True}),
    ("find id:place-1", {"label": "Fixture Shelf A, in Fixture Living Room 🛋, 1 item"}),
    ("click id:make-place", None),
    ("wait 600", None),
    ("find id:place-name", {"focused": True}),
    ("type Attic", None),
    ("key enter", None),
    ("wait 1000", None),
    ("find id:place-0", {"label": "Attic, 0 items", "selected": True}),
    ("click id:place-inside", None),
    ("wait 600", None),
    ("type Trunk", None),
    ("key enter", None),
    ("wait 1000", None),
    ("find id:place-1", {"label": "Trunk, in Attic, 0 items", "selected": True}),
    ("find id:places", {"focused": True}),
    ("click id:place-3", None),
    ("wait 300", None),
    ("screenshot {shots}/locations.png", None),
    ("click id:place-move", None),
    ("wait 600", None),
    ("find id:place-choices", {"focused": True}),
    ("find id:choice-3", {"label": "Fixture Living Room 🛋, 0 items", "selected": True}),
    ("screenshot {shots}/location-move.png", None),
    ("key up", None),
    ("key enter", None),
    ("wait 1000", None),
    ("find id:place-2", {"label": "Fixture Shelf A, in Trunk, 1 item", "selected": True}),
    ("click id:place-1", None),
    ("wait 300", None),
    ("click id:place-delete", None),
    ("wait 600", None),
    ("find id:place-text", {"value": "“Trunk” will be deleted. The location in it will move to “Attic”."}),
    ("screenshot {shots}/location-delete.png", None),
    ("click id:place-save", None),
    ("wait 1000", None),
    ("find id:place-1", {"label": "Fixture Shelf A, in Attic, 1 item", "selected": True}),
    ("click id:toggle-theme", None),
    ("wait 300", None),
    ("click label:Light", None),
    ("wait 300", None),
    ("screenshot {shots}/locations-light.png", None),
    ("quit", None),
]
LOCATION_AGAIN_STEPS = [
    ("wait 1500", None),
    ("click id:open-locations", None),
    ("wait 600", None),
    ("find id:place-1", {"label": "Fixture Shelf A, in Attic, 1 item"}),
    ("click id:filter-all", None),
    ("wait 600", None),
    ("click id:search", None),
    ("type Novel", None),
    ("wait 600", None),
    ("key down", None),
    ("wait 600", None),
    ("find id:detail-title", {"value": "Fixture Novel — Ñandú"}),
    ("click id:edit-location", None),
    ("wait 600", None),
    ("find id:choice-0", {"label": "No location", "selected": True}),
    ("key end", None),
    ("key up", None),
    ("screenshot {shots}/location-item.png", None),
    ("key enter", None),
    ("wait 1000", None),
    ("find id:detail-Location", {"value": "Attic › Fixture Shelf A"}),
    ("quit", None),
]

BATCH_AGAIN_STEPS = [
    ("wait 1500", None),
    ("click id:open-scan", None),
    ("wait 400", None),
    ("find id:batch-mode", {"checked": True}),
    ("find id:batch-status", {"label": "3 in the batch: 1 ready to save, 1 duplicate, 1 without details."}),
    ("find id:batch-item-0", {"label": "Made-up Book · A Writer · 1979 · A Press · 9780141036137 · Ready to save"}),
    ("find id:batch-item-2", {"label": "0000000000024 · Not looked up"}),
    ("find id:batch-undo", {"disabled": True}),
    ("find id:batch-save", {"label": "Save 1 item to your collection"}),
    ("click id:batch-save", None),
    ("wait 1500", None),
    ("find id:batch-saved", {"role": "status", "label": "1 item was saved to your collection."}),
    ("find id:batch-status", {"label": "3 in the batch: 1 duplicate, 1 without details, 1 saved."}),
    ("find id:scan-field", {"focused": True}),
    ("screenshot {shots}/batch-saved.png", None),
    ("click id:batch-discard", None),
    ("wait 400", None),
    ("find id:batch-discard-question", {"role": "alert", "label": "Discard this batch? The 2 items that aren't saved can't be brought back."}),
    ("click id:batch-discard-yes", None),
    ("wait 800", None),
    ("find id:batch-status", {"label": "Nothing is in the batch yet."}),
    ("click id:batch-history", None),
    ("wait 800", None),
    ("click id:past-0", None),
    ("wait 400", None),
    ("find id:past-item-0", {"label": "Made-up Book · A Writer · 1979 · A Press · 9780141036137 · Saved"}),
    ("find id:past-item-1", {"label": "5012345678900 · Duplicate"}),
    ("screenshot {shots}/batch-history.png", None),
    ("quit", None),
]

SCAN_STEPS = [
    ("wait 1500", None),
    ("click id:open-scan", None),
    ("wait 300", None),
    ("find id:scan-field", {"role": "textinput", "label": "Barcode, ISBN or IMDb ID", "focused": True}),
    # An 11-digit scan of an album stored with 12, sent twice.
    ("type 12345678905", None),
    ("key enter", None),
    ("key enter", None),
    ("wait 400", None),
    ("find id:scan-answer", {"role": "status", "label": "012345678905 is in your collection."}),
    ("find id:scan-field", {"value": "", "focused": True}),
    ("screenshot {shots}/scan-found.png", None),
    ("type not a barcode", None),
    ("key enter", None),
    ("wait 300", None),
    ("find id:scan-answer", {"role": "alert", "label": "“not a barcode” isn't a barcode, an ISBN or an IMDb ID."}),
    ("type 0000000000024", None),
    ("key enter", None),
    ("wait 400", None),
    ("find id:scan-answer", {"label": "0000000000024 isn't in your collection."}),
    ("find id:scan-field", {"value": "", "focused": True}),
    ("find id:scan-online", {"visible": None}),
    # The library was given an answer to this one, and no service can be reached.
    ("find id:look-up-online", {"role": "switch", "checked": False}),
    ("click id:look-up-online", None),
    ("wait 300", None),
    ("find id:look-up-online", {"checked": True}),
    ("find id:scan-field", {"focused": True}),
    ("type 4006381333931", None),
    ("key enter", None),
    ("wait 600", None),
    ("find id:scan-online", {"role": "status", "label": "MusicBrainz has it."}),
    ("screenshot {shots}/scan-looked-up.png", None),
    # It is checked, and goes to the wishlist.
    ("click id:save-to-1", None),
    ("wait 300", None),
    ("find id:scan-field", {"focused": True}),
    ("click id:scan-use", None),
    ("wait 600", None),
    ("find id:form-dialog-title", {"value": "Check what was found"}),
    ("find id:form-title", {"value": "Made-up Album with a Rather Long Title (Expanded Edition)", "focused": True}),
    ("find id:form-subtitle", {"value": "A Band"}),
    ("find id:form-save", {"label": "Save to wishlist"}),
    ("screenshot {shots}/scan-check.png", None),
    ("click id:form-save", None),
    ("wait 1200", None),
    ("find id:scan-answer", {"label": "4006381333931 is on your wishlist."}),
    ("find id:scan-use", {"visible": None}),
    ("click id:save-to-0", None),
    # So was an answer to this one, a book.
    ("type 9780141036137", None),
    ("key enter", None),
    ("wait 600", None),
    ("find id:scan-online", {"role": "status", "label": "Open Library has it."}),
    ("find id:scan-release-0", {"label": "Made-up Book · A Writer · 1979 · A Press"}),
    ("screenshot {shots}/scan-book.png", None),
    ("type 0000000000024", None),
    ("key enter", None),
    ("wait 1500", None),
    ("find id:scan-online", {"label": "MusicBrainz couldn't be reached. Check the internet connection, then scan it again."}),
    ("find id:scan-answer", {"label": "0000000000024 isn't in your collection."}),
    ("screenshot {shots}/scan-new.png", None),
    ("click id:scan-add", None),
    ("wait 600", None),
    ("find id:form-barcode", {"value": "Barcode 0000000000024"}),
    ("type Scanned", None),
    ("key enter", None),
    ("wait 600", None),
    ("find id:form-title", {"value": "Scanned", "focused": True}),
    ("screenshot {shots}/scan-form.png", None),
    ("click id:form-save", None),
    ("wait 1200", None),
    ("find id:form-title", {"visible": None}),
    ("find id:scan-answer", {"label": "0000000000024 is in your collection."}),
    ("find id:scan-field", {"value": "", "focused": True}),
    ("find id:collection-status", {"label": "7 items"}),
    # The same title again is asked about, and Enter is no answer.
    ("type 0000000000031", None),
    ("key enter", None),
    ("wait 1500", None),
    ("click id:scan-add", None),
    ("wait 600", None),
    ("type SCANNED", None),
    ("click id:form-save", None),
    ("wait 600", None),
    ("find id:form-duplicate", {"role": "alert", "focused": True}),
    ("find id:form-duplicate-item-0", {"label": "Scanned · Unknown"}),
    ("find id:form-save", {"label": "Save anyway"}),
    ("screenshot {shots}/scan-duplicate.png", None),
    ("key enter", None),
    ("wait 600", None),
    ("find id:form-duplicate", {"focused": True}),
    ("click id:form-cancel", None),
    ("wait 600", None),
    ("find id:collection-status", {"label": "7 items"}),
    ("click id:filter-all", None),
    ("wait 400", None),
    ("find id:scan-field", {"visible": None}),
    ("find id:table", {"focused": True}),
    ("find id:detail-title", {"value": "Scanned"}),
    ("quit", None),
]


FIRST_RUN_STEPS = [
    ("wait 800", None),
    ("find id:welcome-title", {"value": "Welcome to Rusty Media Scanner"}),
    ("find id:welcome-folder", {"value": "~/Library/Application Support/com.paulsnow.rustymediascanner"}),
    ("find id:start-empty", {"role": "button", "label": "Start an empty library"}),
    ("find id:collection-status", {"label": "No library yet"}),
    ("screenshot {shots}/welcome.png", None),
    ("click id:start-empty", None),
    ("wait 800", None),
    ("find id:collection-empty", {"label": "This library has no items yet."}),
    ("find id:collection-status", {"label": "0 items"}),
    ("find id:add-item", {"role": "button"}),
    ("quit", None),
]

FIRST_RUN_REOPENED_STEPS = [
    ("wait 800", None),
    ("find id:collection-status", {"label": "0 items"}),
    ("find id:welcome-title", {"visible": None}),
    ("quit", None),
]


# A first run that imports: cancelled once, then done, then done again over the library it made.
IMPORT_STEPS = [
    ("wait 800", None),
    ("click id:welcome-import", None),
    ("wait 1500", None),
    ("find id:import-items", {"value": "6 items in the collection, 1 on the wishlist and 1 in Trash."}),
    ("find id:import-confirm", {"role": "button", "label": "Import"}),
    ("screenshot {shots}/import-first.png", None),
    ("click id:import-cancel", None),
    ("wait 600", None),
    ("find id:import-title", {"visible": None}),
    ("find id:welcome-title", {"visible": True}),
    ("click id:welcome-import", None),
    ("wait 1500", None),
    ("click id:import-confirm", None),
    ("wait 1500", None),
    ("find id:import-title", {"visible": None}),
    ("find id:collection-status", {"label": "6 items"}),
    ("find id:library-notice", {"role": "status", "label": "Imported 6 items from MyMediaScanner."}),
    ("click id:dismiss-notice", None),
    ("wait 300", None),
    ("click id:open-import", None),
    ("wait 1500", None),
    ("find id:import-confirm", {"role": "button", "label": "Replace library"}),
    ("screenshot {shots}/import-replace.png", None),
    ("click id:import-confirm", None),
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("find id:library-notice", {"label": "Imported 6 items from MyMediaScanner. The library it replaced is kept in the previous folder."}),
    ("quit", None),
]


# Back up, change the library, and restore over it.
BACKUP_STEPS = [
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("click id:open-backup", None),
    ("wait 400", None),
    ("find id:backup-title", {"value": "Backup & restore"}),
    ("click id:backup-create", None),
    ("wait 1200", None),
    ("find id:backup-status", {"role": "status", "label": "Backup saved at ~/mine.sqlite"}),
    ("screenshot {shots}/backup.png", None),
    # Asked for again, the same name is refused.
    ("click id:backup-create", None),
    ("wait 800", None),
    ("find id:backup-error", {"role": "alert", "label": "There is already a file with that name. A backup never replaces a file. Choose another name."}),
    ("click id:backup-done", None),
    ("wait 400", None),
    ("click id:search", None),
    ("key down", None),
    ("key delete", None),
    ("wait 400", None),
    ("click id:delete-confirm", None),
    ("wait 800", None),
    ("find id:collection-status", {"label": "5 items"}),
    ("click id:open-backup", None),
    ("wait 400", None),
    ("click id:backup-restore", None),
    ("wait 1200", None),
    ("find id:import-title", {"value": "Restore a backup"}),
    ("find id:import-items", {"value": "6 items in the collection, 1 on the wishlist and 1 in Trash."}),
    ("find id:import-confirm", {"role": "button", "label": "Replace library"}),
    ("screenshot {shots}/restore.png", None),
    ("click id:import-confirm", None),
    ("wait 1500", None),
    ("find id:import-title", {"visible": None}),
    ("find id:collection-status", {"label": "6 items"}),
    ("find id:library-notice", {"role": "status", "label": "Restored 6 items from a backup. The library it replaced is kept in the previous folder."}),
    ("quit", None),
]

# The same backup, on a first run and over a damaged library.
RESTORE_FIRST_STEPS = [
    ("wait 800", None),
    ("screenshot {shots}/welcome-restore.png", None),
    ("click id:welcome-restore", None),
    ("wait 1200", None),
    ("find id:import-confirm", {"role": "button", "label": "Restore"}),
    ("click id:import-confirm", None),
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("find id:library-notice", {"label": "Restored 6 items from a backup."}),
    ("quit", None),
]
# Quits at once: what was just changed is saved all the same. The sizes fit CI's 1024 × 768 display.
REMEMBER_STEPS = [
    ("wait 1000", None),
    ("click id:start-empty", None),
    ("wait 1000", None),
    ("resize 900 620", None),
    ("click id:view-grid", None),
    # The detail panel's edge.
    ("drag 600 300 540 300", None),
    ("click id:toggle-theme", None),
    ("wait 300", None),
    ("click label:Dark", None),
    ("wait 300", None),
    ("click id:text-larger", None),
    ("quit", None),
]
REMEMBERED_STEPS = [
    ("wait 1000", None),
    ("windows", {"width": 900, "height": 620}),
    ("find id:text-size", {"label": "Text size 110%"}),
    ("find id:toggle-theme", {"label": "Theme: Dark"}),
    ("find id:grid", {"visible": True}),
    ("screenshot {shots}/remembered.png", None),
    ("wait 700", None),
    ("quit", None),
]
SLOW_SAVE_STEPS = [
    ("wait 1500", None),
    ("click id:view-grid", None),
    ("quit", None),
]
# A resize, so that the place is saved as the window now reports it.
PLACED_STEPS = [
    ("wait 1000", None),
    ("windows", {"width": 900, "height": 620}),
    ("resize 910 620", None),
    ("wait 800", None),
    ("quit", None),
]
# Five of the six covers are kept in the folder already, so no service is asked for them. The sixth is
# at a name that can never exist (RFC 2606), so its card keeps the placeholder.
COVERS_STEPS = [
    ("wait 1000", None),
    ("click id:view-grid", None),
    ("wait 500", None),
    ("click id:open-covers", None),
    ("wait 700", None),
    ("find id:show-covers", {"role": "switch", "visible": True}),
    ("screenshot {shots}/covers-dialog.png", None),
    ("wait 700", None),
    ("click id:show-covers", None),
    ("click id:covers-done", None),
    ("wait 1500", None),
    ("click label:\"Fixture Game, Game\"", None),
    ("wait 700", None),
    ("find id:detail-cover", {"visible": True}),
    ("screenshot {shots}/covers.png", None),
    ("wait 700", None),
    ("quit", None),
]
# The proxy lets nothing out, so the first service that is asked can't be reached.
MISSING_STEPS = [
    ("wait 1000", None),
    ("click id:open-covers", None),
    ("wait 700", None),
    ("find id:missing-covers", {"role": "status", "label": "7 items in your collection and wishlist have no cover. 5 of them can't be looked for yet: only music and books can."}),
    ("find id:missing-online", {"role": "switch", "checked": False}),
    ("screenshot {shots}/missing-covers.png", None),
    ("click id:missing-online", None),
    ("wait 400", None),
    ("find id:missing-online", {"checked": True}),
    ("find id:missing-look", {"label": "Look for 2 covers"}),
    ("click id:missing-look", None),
    ("wait 2500", None),
    ("find id:missing-said", {"role": "alert"}),
    ("screenshot {shots}/missing-covers-trouble.png", None),
    ("click id:covers-done", None),
    ("wait 400", None),
    ("quit", None),
]
RESTORE_DAMAGED_STEPS = [
    ("wait 1000", None),
    ("find id:collection-status", {"label": "Library unavailable"}),
    ("screenshot {shots}/damaged.png", None),
    ("click id:refused-restore", None),
    ("wait 1200", None),
    ("click id:import-confirm", None),
    ("wait 1500", None),
    ("find id:collection-status", {"label": "6 items"}),
    ("quit", None),
]


def drive(steps, *args, home=None, choose=None, save=None):
    """Runs the app through the steps and returns how many there were and what went wrong. `choose` is
    the file the app takes as chosen, and `save` the new file it is given, because the driver can't
    work the system's file panels. Nothing it asks for leaves this computer: its proxy isn't there."""
    steps = [(c, e) for c, e in steps if SHOTS or not c.startswith("screenshot")]
    script = "".join(command.format(shots=SHOTS) + "\n" for command, _ in steps)
    env = {name: value for name, value in os.environ.items() if not name.lower().endswith("_proxy")}
    env = dict(env, GPUI_KIT_DRIVER="stdin", ALL_PROXY="http://127.0.0.1:9", NO_PROXY="", **({"HOME": str(home)} if home else {}), **({"RUSTY_MEDIA_OPEN_FILE": str(choose)} if choose else {}), **({"RUSTY_MEDIA_SAVE_FILE": str(save)} if save else {}))
    run = subprocess.run([str(ROOT / "target/debug/rusty-media-scanner"), *args], input=script, capture_output=True, text=True, env=env, timeout=180)
    replies = [json.loads(line) for line in run.stdout.splitlines() if line.startswith("{")]
    failures = []
    if "timed out waiting on app_will_quit" in run.stderr:
        failures.append("the app quit before it had finished: GPUI waits only 200 ms")
    for index, (command, expected) in enumerate(steps):
        reply = replies[index] if index < len(replies) else None
        if reply is None or not reply.get("ok"):
            failures.append(f"{command}: {reply}")
            continue
        if expected:
            element = (reply.get("elements") or reply.get("windows") or [{}])[0]
            wrong = {k: element.get(k) for k, v in expected.items() if element.get(k) != v}
            if wrong:
                failures.append(f"{command}: expected {expected}, got {wrong}")
    return len(steps), failures


def check_log(data, added):
    """The app's own log after both runs: what happened, by ID, and nothing from the library or its path."""
    log = data / "logs" / "rusty-media-scanner.log"
    if not log.exists():
        return [f"no log file at {log}"]
    text = log.read_text()
    events = [line.split("::collection_table: ")[-1].split("rusty_media_scanner::logging: ")[-1].split(" version=")[0]
              for line in text.splitlines() if " rusty_media_scanner::" in line]
    expected = [
        "log file started",
        "library opened items=6 trash=1",
        "item deleted item=med-dvd-legacy",
        "item deleted item=med-game-1",
        "item restored item=med-dvd-legacy",
        "item edited item=med-dvd-legacy",
        f"item added item={added}",
        f"item rated item={added}",
        "a tag was saved change=add item=med-film-1",
        "a tag was saved change=assign tag=tag-watch item=med-film-1",
        "a tag was saved change=remove tag=tag-fav item=med-film-1",
        "a shelf was saved change=create item=med-film-1",
        "a shelf was saved change=take off shelf=shelf-main item=med-film-1",
        "log file started",
        "library opened items=6 trash=2",
    ]
    failures = [] if events == expected else [f"log: expected {expected}, got {events}"]
    return failures + [f"the log holds {private!r}" for private in ("Fixture", "Edited", "Solaris", "Gift", "Hall", str(data), str(Path.home())) if private in text]


def check_library():
    """Deletes, restores, edits and adds in a temporary library, then checks what a restart and the database show."""
    with tempfile.TemporaryDirectory() as folder:
        backup, data = Path(folder) / "backup.sqlite", Path(folder) / "data"
        shutil.copy(ROOT / "tests/fixtures/flutter-schema-26-populated/snapshot.sqlite", backup)
        data.mkdir()
        storage = ["cargo", "run", "--locked", "-q", "-p", "scanner-storage", "--bin", "rms-storage", "--"]
        subprocess.run([*storage, "--data-dir", str(data), "import", str(backup)], cwd=ROOT, check=True, capture_output=True)
        [library] = data.glob("*.sqlite")

        def rows(sql):
            db = sqlite3.connect(library)
            try:
                return db.execute(sql).fetchall()
            finally:
                db.close()

        def logged():
            return rows("SELECT entity_id, operation FROM sync_log ORDER BY created_at, rowid")

        before = len(logged())
        first, failures = drive(LIBRARY_STEPS, "--data-dir", str(data))
        second, reopened = drive(REOPENED_STEPS, "--data-dir", str(data))
        changes = logged()[before:]
        stored = rows("SELECT id, media_type, format, extra_metadata, substr(barcode, 1, 7) FROM media_items WHERE title = 'Solaris'")
        added = stored[0][0] if stored else None
        if [row[1:] for row in stored] != [("film", "Blu-ray", '{"resolution":"1080p"}', "MANUAL-")]:
            reopened.append(f"the added item is stored as {stored}")
        [(gift,)] = rows("SELECT id FROM tags WHERE name = 'Gift for Zoë'") or [(None,)]
        [(hall,)] = rows("SELECT id FROM shelves WHERE name = 'Hall, top'") or [(None,)]
        expected = [("med-dvd-legacy", "delete"), ("med-game-1", "delete"), ("med-dvd-legacy", "update"),
                    ("med-dvd-legacy", "update"), (added, "insert"), (added, "update"),
                    (gift, "insert"), (f"med-film-1|{gift}", "insert"), ("med-film-1|tag-watch", "insert"), ("med-film-1|tag-fav", "delete"),
                    (hall, "insert"), (f"{hall}|med-film-1", "insert"), ("shelf-main|med-film-1", "delete")]
        if changes != expected:
            reopened.append(f"sync_log after the changes: expected {expected}, got {changes}")
        reopened += check_log(data, added)
        return first + second, failures + reopened


def scan_library(folder):
    """A library made from the committed snapshot, given the answers to two barcodes that no service can be asked about."""
    backup, data = Path(folder) / "backup.sqlite", Path(folder) / "data"
    shutil.copy(ROOT / "tests/fixtures/flutter-schema-26-populated/snapshot.sqlite", backup)
    data.mkdir()
    storage = ["cargo", "run", "--locked", "-q", "-p", "scanner-storage", "--bin", "rms-storage", "--"]
    subprocess.run([*storage, "--data-dir", str(data), "import", str(backup)], cwd=ROOT, check=True, capture_output=True)
    db = sqlite3.connect(data / "library.sqlite")
    answer = {"id": "made-up", "title": "Made-up Album with a Rather Long Title (Expanded Edition)", "date": "2001",
              "artist-credit": [{"name": "A Band"}], "media": [{"format": "CD"}]}
    book = {"title": "Made-up Book", "authors": [{"name": "A Writer"}], "publishers": [{"name": "A Press"}],
            "publish_date": "October 12, 1979"}
    for row in [("4006381333931", "music", json.dumps(answer), "musicbrainz"),
                ("9780141036137", "book", json.dumps(book), "open_library")]:
        db.execute("INSERT INTO barcode_cache VALUES (?, ?, ?, ?, ?)", (*row, int(time.time() * 1000)))
    db.commit()
    db.close()
    return data


def check_scan():
    """Scans into a temporary library, and checks what was stored for the item added from a scan."""
    with tempfile.TemporaryDirectory() as folder:
        data = scan_library(folder)
        steps, failures = drive(SCAN_STEPS, "--data-dir", str(data))
        db = sqlite3.connect(data / "library.sqlite")
        stored = db.execute("SELECT title, barcode, barcode_type FROM media_items ORDER BY rowid DESC LIMIT 1").fetchall()
        wished = db.execute("SELECT barcode, source_apis, acquired_at, json_extract(extra_metadata, '$.musicbrainz_release_id') "
                            "FROM media_items WHERE ownership_status = 'wishlist' ORDER BY rowid DESC LIMIT 1").fetchall()
        db.close()
        if wished != [("4006381333931", '["musicbrainz"]', None, "made-up")]:
            failures.append(f"the wishlist item is stored as {wished}")
        if stored != [("Scanned", "0000000000024", "ean13")]:
            failures.append(f"the scanned item is stored as {stored}")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        if (searches := text.count("a barcode was looked for")) != 8:
            failures.append(f"expected 8 searches, for six scans and the two items saved, got {searches}")
        lookups = [line.split("::scan: ")[-1].split(" ms=")[0] for line in text.splitlines() if "looked up" in line]
        expected = ['a barcode was looked up source="musicbrainz" answer="one" was_kept=true',
                    'a barcode was looked up source="open_library" answer="one" was_kept=true',
                    *['a barcode couldn\'t be looked up source="musicbrainz" trouble=Unreachable'] * 2]
        if lookups != expected:
            failures.append(f"lookups in the log: expected {expected}, got {lookups}")
        failures += [f"the log holds {code!r}"
                     for code in ("12345678905", "0000000000024", "4006381333931", "9780141036137", "Scanned", "Made-up") if code in text]
        return steps, failures


def check_batch():
    """Scans a batch, leaves it, and in a second run saves what is ready and discards the rest."""
    with tempfile.TemporaryDirectory() as folder:
        data = scan_library(folder)
        first, failures = drive(BATCH_STEPS, "--data-dir", str(data))
        second, more = drive(BATCH_AGAIN_STEPS, "--data-dir", str(data))
        db = sqlite3.connect(data / "library.sqlite")
        stored = db.execute("SELECT barcode, batch_queue_items.status, batch_sessions.status FROM batch_queue_items JOIN batch_sessions "
                            "ON session_id = batch_sessions.id WHERE batch_sessions.id != 'bs-done' ORDER BY sort_order").fetchall()
        saved = db.execute("SELECT title, ownership_status, (SELECT count(*) FROM sync_log WHERE entity_id = media_items.id) "
                           "FROM media_items WHERE barcode = '9780141036137'").fetchall()
        db.close()
        if stored != [("9780141036137", "saved", "discarded"), ("5012345678900", "duplicate", "discarded"), ("0000000000024", "notFound", "discarded")]:
            failures.append(f"the batch is stored as {stored}")
        if saved != [("Made-up Book", "owned", 1)]:
            failures.append(f"the item of the batch was saved as {saved}")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        failures += [f"the log holds {code!r}" for code in ("9780141036137", "5012345678900", "0000000000024", "Made-up") if code in text]
        return first + second, failures + more


def check_shelves():
    """Moves items on a shelf, makes, renames and deletes another, and looks again after a restart."""
    with tempfile.TemporaryDirectory() as folder:
        data = scan_library(folder)
        db = sqlite3.connect(data / "library.sqlite")
        db.execute("INSERT INTO shelves (id, name, description, updated_at) VALUES ('hall', 'Hall', 'By the door', 1)")
        db.executemany("INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at) VALUES ('hall', ?, ?, 1)",
                       [("med-book-1", 0), ("med-tv-1", 1), ("med-game-1", 2), ("med-film-1", 3)])
        db.commit()
        db.close()
        first, failures = drive(SHELF_STEPS, "--data-dir", str(data))
        second, more = drive(SHELF_AGAIN_STEPS, "--data-dir", str(data))
        db = sqlite3.connect(data / "library.sqlite")
        stored = db.execute("SELECT media_item_id, position FROM shelf_items WHERE shelf_id = 'hall' AND deleted = 0 ORDER BY position").fetchall()
        attic = db.execute("SELECT deleted, (SELECT group_concat(operation) FROM sync_log WHERE entity_id = shelves.id) "
                           "FROM shelves WHERE name = 'Attic, right'").fetchall()
        db.close()
        if stored != [("med-tv-1", 0), ("med-film-1", 1), ("med-game-1", 2), ("med-book-1", 3)]:
            failures.append(f"the shelf is stored as {stored}")
        if attic != [(1, "insert,update,delete")]:
            failures.append(f"the deleted shelf is stored as {attic}")
        third, late = check_quitting_while_moving(data)
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        failures += [f"the log holds {name!r}" for name in ("Hall", "Attic", "Fixture", "By the door") if name in text]
        return first + second + third, failures + more + late


def check_quitting_while_moving(data):
    """Moves an item three times and quits with the keys at once. The library is locked by another
    program for a second meanwhile, so none of the moves is saved yet when the app is told to quit."""
    steps = ["wait 1500", "click id:open-shelves", "wait 600", "click id:shelf-hall", "wait 600", "click id:shelf-item-0", "wait 300"]
    app = subprocess.Popen([str(ROOT / "target/debug/rusty-media-scanner"), "--data-dir", str(data)], text=True,
                           stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                           env=dict(os.environ, GPUI_KIT_DRIVER="stdin"))
    db = sqlite3.connect(data / "library.sqlite", isolation_level=None)
    failures = []
    try:
        app.stdin.write("".join(step + "\n" for step in steps))
        app.stdin.flush()
        for step in steps:
            if not json.loads(app.stdout.readline()).get("ok"):
                failures.append(f"{step} failed before quitting")
        # Not IMMEDIATE: then a move could be read, and SQLite would refuse to write it without waiting.
        db.execute("BEGIN EXCLUSIVE")
        app.stdin.write("key alt-down\nkey alt-down\nkey alt-down\nkey secondary-q\n")
        app.stdin.flush()
        time.sleep(1)
        if app.poll() is not None:
            failures.append("the app quit before the moves were saved")
        db.execute("ROLLBACK")
        if app.wait(timeout=30) != 0:
            failures.append(f"Quit ended the app with {app.returncode}")
    except (subprocess.TimeoutExpired, ValueError) as error:
        failures.append(f"quitting while moving: {error}")
    finally:
        app.kill()
        app.wait()
    stored = [row[0] for row in db.execute("SELECT media_item_id FROM shelf_items WHERE shelf_id = 'hall' AND deleted = 0 ORDER BY position")]
    db.close()
    if stored != ["med-film-1", "med-game-1", "med-book-1", "med-tv-1"]:
        failures.append(f"after quitting at once the shelf is stored as {stored}")
    return len(steps) + 4, failures


def check_locations():
    """Makes, moves and deletes locations, and puts an item in one after a restart."""
    with tempfile.TemporaryDirectory() as folder:
        data = scan_library(folder)
        first, failures = drive(LOCATION_STEPS, "--data-dir", str(data))
        second, more = drive(LOCATION_AGAIN_STEPS, "--data-dir", str(data))
        db = sqlite3.connect(data / "library.sqlite")
        stored = db.execute("SELECT l.name, p.name FROM locations l LEFT JOIN locations p ON p.id = l.parent_id "
                            "WHERE l.deleted = 0 ORDER BY l.name").fetchall()
        trunk = db.execute("SELECT deleted, (SELECT group_concat(operation) FROM sync_log WHERE entity_id = locations.id) "
                           "FROM locations WHERE name = 'Trunk'").fetchall()
        items = db.execute("SELECT id FROM media_items WHERE location_id = 'loc-shelf' ORDER BY id").fetchall()
        db.close()
        if stored != [("Attic", None), ("Fixture Living Room 🛋", None), ("Fixture Shelf A", "Attic")]:
            failures.append(f"the locations are stored as {stored}")
        if trunk != [(1, "insert,delete")]:
            failures.append(f"the deleted location is stored as {trunk}")
        if items != [("med-book-1",), ("med-film-1",)]:
            failures.append(f"on the shelf are {items}")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        failures += [f"the log holds {name!r}" for name in ("Attic", "Trunk", "Fixture") if name in text]
        return first + second, failures + more


def check_first_run():
    """A plain launch with HOME in a temporary folder: the default library is made only when asked."""
    with tempfile.TemporaryDirectory() as home:
        data = Path(home) / "Library/Application Support/com.paulsnow.rustymediascanner"
        first, failures = drive(FIRST_RUN_STEPS, home=home)
        if not (data / "library.sqlite").exists():
            failures.append(f"no library at {data} after Start an empty library")
        second, reopened = drive(FIRST_RUN_REOPENED_STEPS, home=home)
        log = data / "logs" / "rusty-media-scanner.log"
        text = log.read_text() if log.exists() else ""
        events = [line.split("::collection_table: ")[-1].split("rusty_media_scanner::logging: ")[-1].split(" version=")[0]
                  for line in text.splitlines() if " rusty_media_scanner::" in line]
        expected = ["log file started", "library created", "library opened items=0 trash=0",
                    "log file started", "library opened items=0 trash=0"]
        if events != expected:
            reopened.append(f"first-run log: expected {expected}, got {events}")
        if home in text:
            reopened.append("the first-run log holds the home folder")
        return first + second, failures + reopened


def check_import():
    """Imports a MyMediaScanner backup from the window, on a first run and over a library."""
    with tempfile.TemporaryDirectory() as home:
        backup = Path(home) / "backup.db"
        shutil.copy(ROOT / "tests/fixtures/flutter-schema-27-populated/snapshot.sqlite", backup)
        original = backup.read_bytes()
        data = Path(home) / "Library/Application Support/com.paulsnow.rustymediascanner"
        count, failures = drive(IMPORT_STEPS, home=home, choose=backup)
        if backup.read_bytes() != original or sorted(p.name for p in Path(home).glob("backup*")) != ["backup.db"]:
            failures.append("the backup, or the folder it is in, was changed")
        kept = [p.name for p in (data / "previous").glob("*")]
        if len(kept) != 1:
            failures.append(f"previous should hold the one library replaced, got {kept}")
        left = sorted(p.name for p in (data / "work").rglob("*") if p.is_file())
        if left != ["import-report.json"] * 2:
            failures.append(f"work should hold only the two reports, got {left}")
        log = data / "logs" / "rusty-media-scanner.log"
        text = log.read_text() if log.exists() else ""
        imported = "a MyMediaScanner backup was imported schema=27 items=6 pending=35"
        if text.count(imported) != 2 or text.count("log file started") != 1:
            failures.append(f"the import log: {text}")
        failures += [f"the import log holds {private!r}" for private in ("Fixture", home) if private in text]
        return count, failures


def check_backup():
    """Backs a library up from the window and restores it: over a changed library, on a first run and
    over a damaged library."""
    with tempfile.TemporaryDirectory() as home:
        source, backup, data = Path(home) / "backup.db", Path(home) / "mine.sqlite", Path(home) / "data"
        shutil.copy(ROOT / "tests/fixtures/flutter-schema-27-populated/snapshot.sqlite", source)
        storage = ["cargo", "run", "--locked", "-q", "-p", "scanner-storage", "--bin", "rms-storage", "--"]
        subprocess.run([*storage, "--data-dir", str(data), "import", str(source)], cwd=ROOT, check=True, capture_output=True)
        work = sorted(p.name for p in (data / "work").iterdir())
        count, failures = drive(BACKUP_STEPS, "--data-dir", str(data), home=home, choose=backup, save=backup)
        if not backup.exists():
            return count, failures + ["no backup was saved"]
        original = backup.read_bytes()
        if [p.name for p in Path(home).glob("mine*")] != ["mine.sqlite"]:
            failures.append("something was left beside the backup")
        [kept] = (data / "previous").glob("*") if (data / "previous").exists() else [None]
        for library, trash in ((kept, 2), (data / "library.sqlite", 1)):
            db = sqlite3.connect(library)
            found = db.execute("SELECT count(*) FROM media_items WHERE deleted <> 0").fetchone()[0]
            db.close()
            if found != trash:
                failures.append(f"{library} should have {trash} in Trash, got {found}")
        if sorted(p.name for p in (data / "work").iterdir()) != work:
            failures.append("the restore left its workspace")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        for line in ("backup saved rows=8", "the backup couldn't be saved error=the file already exists", "a backup was restored items=6"):
            if text.count(line) != 1:
                failures.append(f"the log should have {line!r} once: {text}")
        failures += [f"the backup log holds {private!r}" for private in ("Fixture", "mine.sqlite", home) if private in text]

        fresh = Path(home) / "fresh"
        first, failed = drive(RESTORE_FIRST_STEPS, "--data-dir", str(fresh), home=home, choose=backup)
        failures += failed
        if (fresh / "previous").exists() and list((fresh / "previous").iterdir()):
            failures.append("a first run replaced something")

        (fresh / "library.sqlite").write_bytes(b"\xab" * 8192)
        second, failed = drive(RESTORE_DAMAGED_STEPS, "--data-dir", str(fresh), home=home, choose=backup)
        failures += failed
        if [p.read_bytes() for p in (fresh / "previous").glob("*")] != [b"\xab" * 8192]:
            failures.append("the damaged library wasn't kept as it was")
        if backup.read_bytes() != original:
            failures.append("restoring changed the backup")
        return count + first + second, failures


def check_remembered():
    """The window's place and size, the view, the text size, the theme and the detail panel's width come back, and don't creep at each launch."""
    with tempfile.TemporaryDirectory() as home:
        data = Path(home) / "data"
        file = data / "settings.json"

        def saved():
            settings = json.loads(file.read_text())["settings"] if file.exists() else {}
            return {key: settings.get(key) for key in ("window_x", "window_y", "window_width", "window_height", "collection_view_mode", "text_scale_factor", "theme_brightness", "detail_panel_width")}

        count, failures = drive(REMEMBER_STEPS, "--data-dir", str(data), home=home)
        first = saved()
        chosen = {"window_width": 900, "window_height": 620, "collection_view_mode": "grid", "text_scale_factor": 1.1, "theme_brightness": "dark", "detail_panel_width": 360}
        if {key: first[key] for key in chosen} != chosen:
            log = data / "logs" / "rusty-media-scanner.log"
            return count, failures + [f"settings after the first run: expected {chosen}, got {first}; the log: {log.read_text() if log.exists() else None}"]
        before = file.read_bytes()
        steps, failed = drive(REMEMBERED_STEPS, "--data-dir", str(data), home=home)
        count, failures = count + steps, failures + failed
        if file.read_bytes() != before:
            failures.append(f"a launch that changed nothing changed the settings to {saved()}")
        # The driver can't move a window, so it is told where it was.
        written = json.loads(before)
        written["settings"].update(window_x=40, window_y=45)
        file.write_text(json.dumps(written))
        steps, failed = drive(PLACED_STEPS, "--data-dir", str(data), home=home)
        placed, expected = saved(), dict(first, window_x=40, window_y=45, window_width=910)
        if placed != expected:
            failed.append(f"the window's place (GPUI finds no display while they are all asleep): expected {expected}, got {placed}")
        return count + steps, failures + failed


def check_slow_save():
    """Quitting waits for the settings, however slow the disk is."""
    with tempfile.TemporaryDirectory() as home:
        data = Path(home) / "data"
        file, log = data / "settings.json", data / "logs" / "rusty-media-scanner.log"
        storage = ["cargo", "run", "--locked", "-q", "-p", "scanner-storage", "--bin", "rms-storage", "--"]
        subprocess.run([*storage, "--data-dir", str(data), "add", "book", "Fixture"], cwd=ROOT, check=True, capture_output=True)

        def slow_disk():
            """A pipe in the settings' place, once they have been read at the start. Saving reads them
            again, which takes half a second."""
            end = time.monotonic() + 30
            while not (log.exists() and "library opened" in log.read_text()):
                if time.monotonic() > end:
                    return
                time.sleep(0.02)
            os.mkfifo(file)
            while time.monotonic() < end:
                try:
                    pipe = os.open(file, os.O_WRONLY | os.O_NONBLOCK)
                except OSError:  # Nobody is reading yet.
                    time.sleep(0.02)
                    continue
                time.sleep(0.5)
                try:
                    os.write(pipe, b'{"version": 1, "settings": {}}')
                except BrokenPipeError:  # The app has gone.
                    pass
                os.close(pipe)
                return

        disk = threading.Thread(target=slow_disk)
        disk.start()
        count, failures = drive(SLOW_SAVE_STEPS, "--data-dir", str(data), home=home)
        disk.join()
        if not file.is_file():
            return count, failures + ["quitting lost the view that was chosen just before"]
        view = json.loads(file.read_text())["settings"].get("collection_view_mode")
        if view != "grid":
            failures.append(f"the view after a slow save: expected grid, got {view}")
        return count, failures


def picture(colour):
    """A 300 × 450 PNG of one colour."""
    def chunk(name, body):
        return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))
    rows = (b"\0" + bytes(colour) * 300) * 450
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 300, 450, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def check_covers():
    """Covers appear once they are turned on, and the setting is kept. Asks nobody for anything."""
    with tempfile.TemporaryDirectory() as home:
        source, data = Path(home) / "backup.db", Path(home) / "data"
        shutil.copy(ROOT / "tests/fixtures/flutter-schema-27-populated/snapshot.sqlite", source)
        storage = ["cargo", "run", "--locked", "-q", "-p", "scanner-storage", "--bin", "rms-storage", "--"]
        subprocess.run([*storage, "--data-dir", str(data), "import", str(source)], cwd=ROOT, check=True, capture_output=True)
        db = sqlite3.connect(data / "library.sqlite")
        db.execute("UPDATE media_items SET cover_url = 'https://covers.invalid/' || id || '.png'")
        db.commit()
        ids = [row[0] for row in db.execute("SELECT id FROM media_items WHERE id <> 'med-dvd-legacy' ORDER BY id")]
        db.close()
        kept = data / "covers"
        kept.mkdir()
        for n, item in enumerate(ids):
            name = hashlib.sha256(f"https://covers.invalid/{item}.png".encode()).hexdigest()
            (kept / name).write_bytes(picture((40 + 30 * n, 90, 220 - 25 * n)))
        count, failures = drive(COVERS_STEPS, "--data-dir", str(data), home=home)
        if json.loads((data / "settings.json").read_text())["settings"].get("show_covers") is not True:
            failures.append("showing covers wasn't kept")
        if len(list(kept.iterdir())) != len(ids):
            failures.append("a cover was kept that nobody could have sent")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        if text.count("a cover couldn't be loaded") != 1:
            failures.append(f"the log should say once that a cover couldn't be loaded: {text}")
        failures += [f"the covers log holds {private!r}" for private in ("covers.invalid", "Fixture", "med-", home) if private in text]
        return count, failures


def check_missing_covers():
    """Looks for missing covers without a network, which changes nothing."""
    with tempfile.TemporaryDirectory() as folder:
        data = scan_library(folder)
        def library(sql):
            db = sqlite3.connect(data / "library.sqlite")
            rows = db.execute(sql).fetchall()
            db.commit()
            db.close()
            return rows
        library("UPDATE media_items SET cover_url = NULL")
        items = "SELECT id, cover_url, updated_at FROM media_items ORDER BY id"
        before = library(items)
        count, failures = drive(MISSING_STEPS, "--data-dir", str(data))
        if library(items) != before:
            failures.append("an item was changed, though nobody could be asked")
        if json.loads((data / "settings.json").read_text())["settings"].get("look_up_online") is not True:
            failures.append("looking up wasn't kept")
        text = (data / "logs" / "rusty-media-scanner.log").read_text()
        if text.count("no cover could be asked for") != 1:
            failures.append(f"the log should say once that nobody could be asked: {text}")
        if "Fixture" in text:
            failures.append("the log holds a title")
        return count, failures


def check_quitting():
    """The keys for Quit end the app itself, not only its window. The driver's own `quit` and the end of its
    input would end it too, so neither is used."""
    with tempfile.TemporaryDirectory() as home:
        app = subprocess.Popen([str(ROOT / "target/debug/rusty-media-scanner"), "--demo"], text=True,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                               env=dict(os.environ, GPUI_KIT_DRIVER="stdin", HOME=home))
        try:
            app.stdin.write("wait 800\nfind id:collection-status\nkey secondary-q\n")
            app.stdin.flush()
            code = app.wait(timeout=30)
            failures = [] if code == 0 else [f"Quit ended the app with {code}"]
        except subprocess.TimeoutExpired:
            app.kill()
            failures = ["the app was still running 30 seconds after Quit"]
        if '"ok":true' not in app.stdout.read().replace(" ", ""):
            failures.append("the window wasn't there before Quit")
        return 3, failures


def check_demo():
    """The demo, and the system clipboard, which is put back afterwards."""
    pasted, copied = "pasted-from-macos-é", "copied-from-app-ö"
    clipboard = lambda: subprocess.run(["pbpaste"], capture_output=True).stdout
    saved = clipboard()
    try:
        subprocess.run(["pbcopy"], input=pasted.encode(), check=True)
        count, failures = drive(STEPS, "--demo")
        found = clipboard().decode(errors="replace")
    finally:
        # Whatever you copied meanwhile is yours to keep.
        if clipboard().decode(errors="replace") in (pasted, copied):
            subprocess.run(["pbcopy"], input=saved)  # restores plain text only; images or files on the clipboard are lost
    if found not in (pasted, copied):
        failures.append("something else was copied during the check; leave the clipboard alone and run it again")
    elif found != copied:
        failures.append(f"system clipboard after secondary-c: expected {copied!r}, got {found!r}")
    return count, failures


def main():
    subprocess.run(["cargo", "build", "--locked", "-p", "rusty-media-scanner", "--features", "driver"], cwd=ROOT, check=True)
    if SHOTS:
        SHOTS.mkdir(parents=True, exist_ok=True)
    # Each run has its own window and folder. Two at a time: the steps wait fixed times, so a busy
    # computer would make them unreliable.
    with ThreadPoolExecutor(max_workers=2) as pool:
        runs = list(pool.map(lambda check: check(), [check_demo, check_library, check_scan, check_batch, check_shelves, check_locations, check_first_run, check_import, check_backup, check_remembered, check_slow_save, check_covers, check_missing_covers, check_quitting]))
    failures = [failure for _, failed in runs for failure in failed]
    if failures:
        print("FAIL: real-window checks\n  " + "\n  ".join(failures))
        sys.exit(1)
    print(f"OK: {sum(count for count, _ in runs)} real-window steps passed")


if __name__ == "__main__":
    main()
