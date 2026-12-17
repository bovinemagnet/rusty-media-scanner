#!/usr/bin/env python3
"""Check the CUE golden fixtures. Python standard library only.

Usage: python3 check.py

Every expectation in cases.json must match golden.json (what Flutter returned)
exactly, with int, float and null kept distinct. Input files must match their
recorded SHA-256, so a line-ending or encoding change in git is caught.
"""

import hashlib
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent


def strict_equal(a, b):
    """JSON equality that keeps int, float, bool and None distinct."""
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(strict_equal(a[k], b[k]) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b))
    return a == b


def compare(failures, where, actual, expected):
    if not strict_equal(actual, expected):
        failures.append(f"{where}: Flutter returned {actual!r}, expected {expected!r}")


def main():
    failures = []
    cases = json.loads((HERE / "cases.json").read_text(encoding="utf-8"))

    on_disk = {p.name for p in (HERE / "inputs").glob("*.cue")}
    if on_disk != set(cases["inputs"]):
        failures.append(f"inputs/ and cases.json disagree: {sorted(on_disk ^ set(cases['inputs']))}")
    for name, case in cases["inputs"].items():
        path = HERE / "inputs" / name
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() != case["sha256"]:
            failures.append(f"inputs/{name}: bytes changed (SHA-256 mismatch); check .gitattributes")

    golden_path = HERE / "golden.json"
    if not golden_path.is_file():
        failures.append("golden.json does not exist: run generator/cue_golden_test.dart")
    else:
        golden = json.loads(golden_path.read_text(encoding="utf-8"))
        for name, case in cases["inputs"].items():
            actual = golden["inputs"].get(name)
            if actual is None:
                failures.append(f"{name}: missing from golden.json")
                continue
            for field in ("plan", "offsets", "issues"):
                compare(failures, f"{name}/{field}", actual.get(field, "<missing>"), case[field])
            for key, value in case.get("sheet", {}).items():
                compare(failures, f"{name}/sheet.{key}", (actual.get("sheet") or {}).get(key, "<missing>"), value)
            compare(failures, f"{name}/roundtrip", actual.get("roundtrip", "<missing>"), case["roundtrip"])
            if actual.get("sheet") is None:
                failures.append(f"{name}: no sheet JSON recorded")
        for section in ("msf_parse", "msf_format"):
            compare(failures, section, golden.get(section), cases[section])
        for section in ("cddb_lookup", "cddb_calculator"):
            for case in cases[section]:
                compare(failures, f"{section}/{case['id']}", golden.get(section, {}).get(case["id"], "<missing>"), case["expected"])
            extra = set(golden.get(section, {})) - {c["id"] for c in cases[section]}
            if extra:
                failures.append(f"{section}: golden has undeclared cases {sorted(extra)}")

    if failures:
        print(f"FAIL: {len(failures)} check(s) failed")
        for message in failures:
            print(f"  - {message}")
        return 1
    print("OK: CUE golden fixtures match cases.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
