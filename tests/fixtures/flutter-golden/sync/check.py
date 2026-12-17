#!/usr/bin/env python3
"""Check the sync golden fixtures. Python standard library only.

Usage: python3 check.py

1. golden.json (what Flutter returned) must equal the hand-derived expectations
   in cases.json exactly, with int and float kept distinct.
2. The sync_log payloads in the populated schema-26 snapshot must follow wire.json.
3. Payload columns are compared with the Postgres columns that
   postgres-migrations/ creates; the gaps must be exactly the declared ones.
"""

import json
import pathlib
import re
import sqlite3
import sys

HERE = pathlib.Path(__file__).resolve().parent
SNAPSHOT = HERE.parent.parent / "flutter-schema-26-populated" / "snapshot.sqlite"


def strict_equal(a, b):
    """JSON equality that keeps int, float, bool and None distinct."""
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(strict_equal(a[k], b[k]) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b))
    return a == b


def split_top_level(text):
    parts, depth, current = [], 0, ""
    for ch in text:
        depth += (ch == "(") - (ch == ")")
        if ch == "," and depth == 0:
            parts.append(current)
            current = ""
        else:
            current += ch
    return parts + [current]


def server_columns(wire, failures):
    """Columns created by the migrations, read statically (no Postgres server)."""
    columns = {}
    for path in sorted((HERE / "postgres-migrations").glob("*.sql")):
        sql = re.sub(r"--[^\n]*", "", path.read_text(encoding="utf-8"))
        loop = re.search(r"DO \$\$.*?\$\$;", sql, re.S)
        if loop:
            # 008 adds change_txid to every synced table in a PL/pgSQL loop.
            body = loop.group(0)
            listed = re.findall(r"'(\w+)'", body.split("LOOP")[0])
            if "ADD COLUMN IF NOT EXISTS change_txid" not in body or listed != wire["change_txid_tables_from_008"]:
                failures.append(f"{path.name}: the DO block no longer matches the declared change_txid loop")
            for table in listed:
                columns.setdefault(table, []).append("change_txid")
        sql = re.sub(r"DO \$\$.*?\$\$;", "", sql, flags=re.S)
        sql = re.sub(r"CREATE OR REPLACE FUNCTION.*?\$\$;", "", sql, flags=re.S)
        for statement in sql.split(";"):
            statement = " ".join(statement.split())
            create = re.match(r"CREATE TABLE (?:IF NOT EXISTS )?(\w+) \((.*)\)$", statement)
            if create:
                for part in split_top_level(create.group(2)):
                    words = part.split()
                    if words and words[0].upper() not in ("PRIMARY", "UNIQUE", "CONSTRAINT", "FOREIGN", "CHECK"):
                        columns.setdefault(create.group(1), []).append(words[0])
                continue
            alter = re.match(r"ALTER TABLE (\w+) (.*)$", statement)
            if alter:
                for part in split_top_level(alter.group(2)):
                    add = re.match(r"\s*ADD COLUMN (?:IF NOT EXISTS )?(\w+)", part)
                    if not add:
                        failures.append(f"{path.name}: unrecognised ALTER TABLE clause: {part.strip()[:60]}")
                    else:
                        columns.setdefault(alter.group(1), []).append(add.group(1))
                continue
            if statement and not re.match(r"(CREATE (UNIQUE )?INDEX|BEGIN|COMMIT)", statement):
                failures.append(f"{path.name}: unrecognised statement: {statement[:60]}")
    return {table: set(cols) for table, cols in columns.items()}


def main():
    failures = []
    cases = json.loads((HERE / "cases.json").read_text(encoding="utf-8"))
    golden_path = HERE / "golden.json"
    if not golden_path.is_file():
        failures.append("golden.json does not exist: run generator/sync_golden_test.dart")
        golden = None
    else:
        golden = json.loads(golden_path.read_text(encoding="utf-8"))

    if golden is not None:
        for section in ("merge_fields", "detect_conflicts", "merge_with_resolutions"):
            for case in cases[section]:
                actual = golden.get(section, {}).get(case["id"], "<missing>")
                if not strict_equal(actual, case["expected"]):
                    failures.append(f"{section}/{case['id']}: Flutter returned {actual!r}, expected {case['expected']!r}")
            extra = set(golden.get(section, {})) - {c["id"] for c in cases[section]}
            if extra:
                failures.append(f"{section}: golden has undeclared cases {sorted(extra)}")
        for section in ("to_snake_case", "to_camel_case"):
            if not strict_equal(golden.get(section), cases[section]):
                failures.append(f"{section}: Flutter returned {golden.get(section)!r}, expected {cases[section]!r}")

    wire = json.loads((HERE / "wire.json").read_text(encoding="utf-8"))
    db = sqlite3.connect(f"file:{SNAPSHOT}?mode=ro", uri=True)

    if golden is not None:
        # Drift's toJson keys, snake_cased by JsonKeyCase, must be the SQLite
        # column names for every table, or merged rows would lose fields.
        tables = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB 'media_items_fts*'")}
        drift = golden.get("drift_row_keys_snake_case", {})
        if set(drift) != tables:
            failures.append(f"drift_row_keys_snake_case covers {sorted(drift)}, expected all {len(tables)} tables")
        for table, keys in drift.items():
            columns = {row[1] for row in db.execute(f'PRAGMA table_info("{table}")')}
            if set(keys) != columns:
                failures.append(f"{table}: Drift keys snake_cased {sorted(set(keys) ^ columns)} do not match the columns")
    servers = server_columns(wire, failures)
    keys_by_table, seen_ops = {}, set()
    for entity_type, operation, payload in db.execute("SELECT entity_type, operation, payload_json FROM sync_log"):
        table = wire["table_by_entity_type"].get(entity_type)
        if table is None:
            failures.append(f"sync_log entity_type {entity_type!r} is not declared")
            continue
        if operation not in wire["operations"]:
            failures.append(f"sync_log operation {operation!r} is not declared")
        seen_ops.add(operation)
        data = json.loads(payload)
        local = [row[1] for row in db.execute(f'PRAGMA table_info("{table}")')]
        expected_keys = set(local) - set(wire["excluded_local_columns"].get(table, []))
        if set(data) != expected_keys:
            failures.append(f"{entity_type}/{operation}: payload keys differ from the table: "
                            f"extra {sorted(set(data) - expected_keys)}, missing {sorted(expected_keys - set(data))}")
        for field in wire["json_text_fields"].get(table, []):
            if not isinstance(data.get(field), str):
                failures.append(f"{entity_type}/{operation}: {field} is {type(data.get(field)).__name__}, expected a JSON string")
            else:
                json.loads(data[field])
        keys_by_table.setdefault(table, set()).update(data)
    if seen_ops != set(wire["operations"]):
        failures.append(f"snapshot covers operations {sorted(seen_ops)}, declared {wire['operations']}")
    if set(keys_by_table) != set(wire["table_by_entity_type"].values()):
        failures.append(f"snapshot covers tables {sorted(keys_by_table)}")

    missing_on_server = {}
    for table, keys in keys_by_table.items():
        server = servers.get(table)
        if server is None:
            failures.append(f"no migration creates {table}")
            continue
        gap = sorted(keys - server)
        if gap:
            missing_on_server[table] = gap
        unexpected = sorted(server - keys - set(wire["server_managed_columns"]) - set(wire["excluded_local_columns"].get(table, [])))
        if unexpected:
            failures.append(f"{table}: server columns no payload carries: {unexpected}")
    if missing_on_server != wire["payload_columns_missing_on_server"]:
        failures.append(f"payload columns missing on the server: {missing_on_server}, declared {wire['payload_columns_missing_on_server']}")

    if failures:
        print(f"FAIL: {len(failures)} check(s) failed")
        for message in failures:
            print(f"  - {message}")
        return 1
    print("OK: sync golden fixtures match cases.json and wire.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
