#!/usr/bin/env python3
"""Check that the schema-27 DDL is the schema-26 DDL plus exactly the v27 indexes.

Usage: python3 verify.py

Uses only the Python standard library. Builds both fixtures in memory and
compares their sqlite_master entries.
"""

import pathlib
import sqlite3
import sys

HERE = pathlib.Path(__file__).resolve().parent

# The three indexes MyMediaScanner's _createScalingIndexes adds at schema 27
# (commit a33e8e0), as written in app_database.dart.
V27_INDEXES = {
    ("index", "idx_media_items_status", "media_items",
     "CREATE INDEX idx_media_items_status ON media_items (ownership_status, deleted, date_added)"),
    ("index", "idx_rip_albums_media_item", "rip_albums",
     "CREATE INDEX idx_rip_albums_media_item ON rip_albums (media_item_id)"),
    ("index", "idx_rip_tracks_album", "rip_tracks",
     "CREATE INDEX idx_rip_tracks_album ON rip_tracks (rip_album_id, disc_number, track_number)"),
}


def entries(schema_path):
    db = sqlite3.connect(":memory:")
    db.executescript(schema_path.read_text(encoding="utf-8"))
    return set(db.execute(
        "SELECT type, name, tbl_name, sql FROM sqlite_master "
        "WHERE sql IS NOT NULL AND NOT (type='table' AND name GLOB 'media_items_fts_*')"))


def main():
    path_27 = HERE / "schema.sql"
    if not path_27.is_file():
        print(f"FAIL: {path_27} does not exist")
        return 1
    v26 = entries(HERE.parent / "flutter-schema-26" / "schema.sql")
    v27 = entries(path_27)
    failures = []
    if v26 - v27:
        failures.append(f"schema 27 drops or changes: {sorted(v26 - v27)}")
    if v27 - v26 != V27_INDEXES:
        failures.append(f"schema 27 adds {sorted(v27 - v26)}, expected {sorted(V27_INDEXES)}")
    if failures:
        print("FAIL: " + "; ".join(failures))
        return 1
    print("OK: schema 27 is schema 26 plus the three v27 indexes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
