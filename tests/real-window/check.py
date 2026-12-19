#!/usr/bin/env python3
"""Drives the real desktop window through GPUI Kit's driver and checks each reply.

Builds the debug app with `--features driver`, runs it with GPUI_KIT_DRIVER=stdin and sends one
command per step. The driver runs the real platform window and renderer in the background, dispatches
input through GPUI itself (not macOS events) and reads the accessibility facts each element writes;
it does not take focus or move the pointer. macOS keyboard delivery, the OS input method, the system
clipboard and VoiceOver stay manual checks.

Usage: python3 tests/real-window/check.py [screenshot directory]
"""
import json
import os
import subprocess
import sys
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


def main():
    subprocess.run(["cargo", "build", "--locked", "-p", "rusty-media-scanner", "--features", "driver"], cwd=ROOT, check=True)
    steps = [(c, e) for c, e in STEPS if SHOTS or not c.startswith("screenshot")]
    if SHOTS:
        SHOTS.mkdir(parents=True, exist_ok=True)
    script = "".join(command.format(shots=SHOTS) + "\n" for command, _ in steps)
    env = dict(os.environ, GPUI_KIT_DRIVER="stdin")
    saved = subprocess.run(["pbpaste"], capture_output=True).stdout
    try:
        subprocess.run(["pbcopy"], input="pasted-from-macos-é".encode(), check=True)
        run = subprocess.run([str(ROOT / "target/debug/rusty-media-scanner")], input=script, capture_output=True, text=True, env=env, timeout=180)
        copied = subprocess.run(["pbpaste"], capture_output=True).stdout.decode()
    finally:
        subprocess.run(["pbcopy"], input=saved)  # restores plain text only; images or files on the clipboard are lost
    replies = [json.loads(line) for line in run.stdout.splitlines() if line.startswith("{")]
    failures = []
    for index, (command, expected) in enumerate(steps):
        reply = replies[index] if index < len(replies) else None
        if reply is None or not reply.get("ok"):
            failures.append(f"{command}: {reply}")
            continue
        if expected:
            element = (reply.get("elements") or [{}])[0]
            wrong = {k: element.get(k) for k, v in expected.items() if element.get(k) != v}
            if wrong:
                failures.append(f"{command}: expected {expected}, got {wrong}")
    if copied != "copied-from-app-ö":
        failures.append(f"system clipboard after secondary-c: expected 'copied-from-app-ö', got {copied!r}")
    if failures:
        print("FAIL: real-window checks\n  " + "\n  ".join(failures))
        sys.exit(1)
    print(f"OK: {len(steps)} real-window steps passed")


if __name__ == "__main__":
    main()
