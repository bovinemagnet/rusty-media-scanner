#!/usr/bin/env python3
"""Check snapshot.sqlite against manifest.json, independently of Flutter.

Usage: python3 verify.py [path/to/snapshot.sqlite]

Other fixtures reuse it: `main(fixture_dir)` reads `fixture_dir/manifest.json`,
which may name a base manifest in "extends" and override its keys.

Uses only the Python standard library (sqlite3 with FTS5). Opens the snapshot
read-only. Exits non-zero and lists every failed check.
"""

import json
import pathlib
import sqlite3
import sys

HERE = pathlib.Path(__file__).resolve().parent
# Timestamps written by Flutter are milliseconds since the epoch. Anything below
# this (2001-09-09 in milliseconds) would be seconds or a placeholder.
MIN_MS = 1_000_000_000_000


def schema_rows(conn):
    return sorted(
        conn.execute(
            "SELECT type, name, tbl_name, sql FROM sqlite_master "
            "WHERE sql IS NOT NULL AND NOT (type='table' AND name GLOB 'media_items_fts_*')"
        ).fetchall()
    )


def where(key):
    return " AND ".join(f'"{k}" = ?' for k in key), list(key.values())


def load_manifest(fixture_dir):
    manifest = json.loads((fixture_dir / "manifest.json").read_text(encoding="utf-8"))
    # Paths in a manifest are relative to its own directory.
    if "schema_fixture" in manifest:
        manifest["schema_fixture"] = str((fixture_dir / manifest["schema_fixture"]).resolve())
    if "extends" in manifest:
        base = load_manifest((fixture_dir / manifest.pop("extends")).resolve().parent)
        base.update(manifest)
        return base
    return manifest


def main(fixture_dir=HERE):
    manifest = load_manifest(fixture_dir)
    path = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else fixture_dir / "snapshot.sqlite"
    failures = []

    def check(ok, message):
        if not ok:
            failures.append(message)

    if not path.is_file():
        print(f"FAIL: {path} does not exist")
        return 1
    for suffix in ("-wal", "-shm", "-journal"):
        check(not path.with_name(path.name + suffix).exists(), f"leftover {path.name}{suffix}: close the database before copying")

    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)

    check(db.execute("PRAGMA user_version").fetchone()[0] == manifest["user_version"], "user_version")
    check(db.execute("PRAGMA integrity_check").fetchone()[0] == "ok", "integrity_check")
    fk = db.execute("PRAGMA foreign_key_check").fetchall()
    check(fk == [], f"foreign_key_check: {fk}")

    # The populated file has exactly the schema in the empty-schema fixture.
    reference = sqlite3.connect(":memory:")
    reference.executescript(pathlib.Path(manifest["schema_fixture"]).read_text(encoding="utf-8"))
    check(schema_rows(db) == schema_rows(reference), f"schema differs from {manifest['schema_fixture']}")

    for table, expected in manifest["row_counts"].items():
        actual = db.execute(f'SELECT count(*) FROM "{table}"').fetchone()[0]
        check(actual == expected, f"{table}: {actual} rows, expected {expected}")
    tables = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB 'media_items_fts*'")}
    missing = tables - set(manifest["row_counts"]) - {"sync_log"}
    check(not missing, f"tables without a declared row count: {sorted(missing)}")
    empty = [t for t in sorted(tables) if db.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0] == 0]
    check(not empty, f"empty tables: {empty}")
    check(db.execute("SELECT count(*) FROM sync_log").fetchone()[0] >= manifest["sync_log_min_rows"], "sync_log is empty")

    for table, ids in manifest["soft_deleted"].items():
        deleted = {r[0] for r in db.execute(f'SELECT id FROM "{table}" WHERE deleted = 1')}
        check(deleted == set(ids), f"{table}: soft-deleted {sorted(deleted)}, expected {sorted(ids)}")
    join_keys = {"media_item_tags": ("media_item_id", "tag_id"), "shelf_items": ("shelf_id", "media_item_id")}
    for table, pairs in manifest["soft_deleted_joins"].items():
        a, b = join_keys[table]
        deleted = {tuple(r) for r in db.execute(f'SELECT "{a}", "{b}" FROM "{table}" WHERE deleted = 1')}
        check(deleted == {tuple(p) for p in pairs}, f"{table}: soft-deleted {sorted(deleted)}, expected {sorted(map(tuple, pairs))}")

    types = dict(db.execute("SELECT id, media_type FROM media_items").fetchall())
    check(types == manifest["media_types"], f"media_types: {types}")

    def value(entry):
        clause, args = where(entry["key"])
        rows = db.execute(f'SELECT "{entry["column"]}" FROM "{entry["table"]}" WHERE {clause}', args).fetchall()
        if len(rows) != 1:
            failures.append(f'{entry["table"]} {entry["key"]}: {len(rows)} rows, expected 1')
            return None, False
        return rows[0][0], True

    for entry in manifest["exact_values"]:
        actual, found = value(entry)
        check(not found or actual == entry["value"], f'{entry["table"]} {entry["key"]}.{entry["column"]} = {actual!r}, expected {entry["value"]!r}')
    for entry in manifest["json_values"]:
        actual, found = value(entry)
        if found:
            try:
                decoded = json.loads(actual)
            except (TypeError, ValueError):
                decoded = f"<not JSON: {actual!r}>"
            check(decoded == entry["value"], f'{entry["table"]} {entry["key"]}.{entry["column"]} = {decoded!r}, expected {entry["value"]!r}')
    for entry in manifest["not_null"]:
        actual, found = value(entry)
        check(not found or actual is not None, f'{entry["table"]} {entry["key"]}.{entry["column"]} is NULL')
    for entry in manifest["is_null"]:
        actual, found = value(entry)
        check(not found or actual is None, f'{entry["table"]} {entry["key"]}.{entry["column"]} = {actual!r}, expected NULL')

    for entity_type, entity_id in manifest["sync_logged_entities"]:
        n = db.execute("SELECT count(*) FROM sync_log WHERE entity_type = ? AND entity_id = ?", (entity_type, entity_id)).fetchone()[0]
        check(n > 0, f"no sync_log row for {entity_type} {entity_id}")
    bad_payloads = []
    for row_id, payload in db.execute("SELECT id, payload_json FROM sync_log"):
        try:
            json.loads(payload)
        except ValueError:
            bad_payloads.append(row_id)
    check(not bad_payloads, f"sync_log rows with invalid JSON payloads: {bad_payloads}")

    # FTS5's integrity-check is issued as an INSERT, so run it on an in-memory copy.
    copy = sqlite3.connect(":memory:")
    db.backup(copy)
    try:
        copy.execute("INSERT INTO media_items_fts(media_items_fts) VALUES ('integrity-check')")
    except sqlite3.DatabaseError as error:
        failures.append(f"FTS5 integrity-check: {error}")
    for query, ids in manifest["fts_matches"].items():
        found = sorted(r[0] for r in db.execute(
            "SELECT m.id FROM media_items_fts f JOIN media_items m ON m.rowid = f.rowid WHERE media_items_fts MATCH ?", (query,)))
        check(found == sorted(ids), f"FTS {query}: {found}, expected {sorted(ids)}")

    for table, columns in manifest["timestamp_columns_ms"].items():
        for column in columns:
            low = db.execute(f'SELECT min("{column}") FROM "{table}" WHERE "{column}" IS NOT NULL').fetchone()[0]
            check(low is None or low >= MIN_MS, f"{table}.{column}: {low} is not milliseconds since the epoch")

    if failures:
        print(f"FAIL: {len(failures)} check(s) failed for {path}")
        for message in failures:
            print(f"  - {message}")
        return 1
    print(f"OK: {path} matches manifest.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
