#!/usr/bin/env python3
"""Check the audio golden fixtures. Python standard library only.

Usage: python3 check.py

golden.json holds what MyMediaScanner's audio stack returned. This script checks
it against oracles that do not depend on that stack:

- AccurateRip v1/v2 CRCs, disc IDs and URLs: recomputed here from the published
  algorithm on the synthetic PCM from synth.py.
- dBAR parsing and entry matching: the expected structure of the hand-built
  responses in cases.json.
- FLAC decoding: SHA-256 of the PCM the reference `flac` encoder was given
  (recorded in cases.json from dart_flac's fixtures), converted to 16-bit.
- Rip logs: the expected JSON that dart_rip_log's author wrote by hand.
- Defect detection and the app probes: hand-derived expectations in cases.json.
  Defect confidences are doubles and are compared with a tolerance.
"""

import hashlib
import json
import math
import pathlib
import struct
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import synth  # noqa: E402

SKIP = 5 * 588


def ar_crc(words, first, last, v2):
    """AccurateRip CRC over 32-bit stereo samples (positions are 1-based).

    The first track skips positions below 2940 and the last track the final
    2940; the multiplier is always the absolute position. v2 adds the high and
    low halves of each 64-bit product.
    """
    total = len(words)
    start = SKIP - 1 if first else 0
    end = max(total - SKIP, 0) if last else total
    crc = 0
    for i in range(start, end):
        product = words[i] * (i + 1)
        crc += (product & 0xFFFFFFFF) + ((product >> 32) & 0xFFFFFFFF) if v2 else product
    return crc & 0xFFFFFFFF


def disc_id(sample_counts):
    offsets = [0]
    for count in sample_counts[:-1]:
        offsets.append(offsets[-1] + count // 588)
    leadout = offsets[-1] + sample_counts[-1] // 588
    id1 = (sum(offsets) + leadout) & 0xFFFFFFFF
    id2 = (sum((o or 1) * (i + 1) for i, o in enumerate(offsets)) + leadout * (len(offsets) + 1)) & 0xFFFFFFFF
    digits = sum(sum(int(d) for d in str((o + 150) // 75)) for o in offsets)
    seconds = (leadout + 150) // 75 - (offsets[0] + 150) // 75
    cddb = ((digits % 255) << 24) | ((seconds & 0xFFFF) << 8) | (len(offsets) & 0xFF)
    h1 = f"{id1:08x}"
    url = (f"http://www.accuraterip.com/accuraterip/{h1[7]}/{h1[6]}/{h1[5]}/"
           f"dBAR-{len(offsets):03d}-{h1}-{id2:08x}-{cddb:08x}.bin")
    return {"disc_id1": id1, "disc_id2": id2, "cddb_disc_id": cddb, "track_count": len(offsets), "url": url}


def strict_equal(a, b):
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(strict_equal(a[k], b[k]) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b))
    return a == b


def close_equal(a, b, tolerance):
    """As strict_equal, but floats may differ by `tolerance`."""
    if isinstance(a, float) and isinstance(b, float):
        return math.isclose(a, b, abs_tol=tolerance)
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(close_equal(a[k], b[k], tolerance) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(close_equal(x, y, tolerance) for x, y in zip(a, b))
    return a == b


def main():
    failures = []

    def expect(where, actual, expected):
        if not strict_equal(actual, expected):
            failures.append(f"{where}: Flutter returned {actual!r}, expected {expected!r}")

    cases = json.loads((HERE / "cases.json").read_text(encoding="utf-8"))
    for name, digest in cases["input_sha256"].items():
        path = HERE / "inputs" / name
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            failures.append(f"inputs/{name}: missing or bytes changed (SHA-256 mismatch)")
    on_disk = {str(p.relative_to(HERE / "inputs")) for p in (HERE / "inputs").rglob("*") if p.is_file() and p.name != ".gitattributes"}
    if on_disk != set(cases["input_sha256"]):
        failures.append(f"inputs/ and cases.json disagree: {sorted(on_disk ^ set(cases['input_sha256']))}")

    pcm = synth.all_pcm(cases)
    for name, digest in cases["synthetic_sha256"].items():
        if hashlib.sha256(pcm[name]).hexdigest() != digest:
            failures.append(f"synth.py no longer produces {name} (SHA-256 mismatch)")

    golden_path = HERE / "golden.json"
    if not golden_path.is_file():
        failures.append("golden.json does not exist: run generator/audio_golden_test.dart")
        return report(failures)
    golden = json.loads(golden_path.read_text(encoding="utf-8"))

    # AccurateRip: independent oracle.
    ar, gar = cases["accuraterip"], golden["accuraterip"]
    words = {t["id"]: list(struct.unpack(f"<{t['samples']}I", pcm[f"ar-{t['id']}.pcm"])) for t in ar["tracks"]}
    for case in ar["crc"]:
        w = words[case["track"]]
        want = {"v1": ar_crc(w, case["first"], case["last"], False), "v2": ar_crc(w, case["first"], case["last"], True)}
        expect(f"accuraterip.crc/{case['id']}", gar["crc"].get(case["id"]), want)
    diverged = [c["id"] for c in ar["crc"] if gar["crc"].get(c["id"], {}).get("v1") != gar["crc"].get(c["id"], {}).get("v2")]
    if not diverged:
        failures.append("accuraterip.crc: no case has v1 != v2, so the v2 high-half sum is untested")
    for case in ar["disc_ids"]:
        expect(f"accuraterip.disc_ids/{case['id']}", gar["disc_ids"].get(case["id"]), disc_id(case["sample_counts"]))
    for case in ar["dbar"]:
        expect(f"accuraterip.dbar/{case['id']}", gar["dbar"].get(case["id"], "<missing>"), case["expected"])
        expect(f"accuraterip.matches/{case['id']}", gar["matches"].get(case["id"], "<missing>"), case.get("expected_matches"))

    # FLAC decoding and metadata.
    for name, case in cases["flac"].items():
        actual = golden["flac"].get(name, {})
        for key in ("decoded_sha256", "decoded_bytes", "error"):
            if key in case:
                expect(f"flac/{name}.{key}", actual.get(key, "<missing>"), case[key])
        for key, value in case.get("metadata", {}).items():
            expect(f"flac/{name}.metadata.{key}", (actual.get("metadata") or {}).get(key, "<missing>"), value)

    # Rip logs against dart_rip_log's hand-written expectations.
    for name, expected_file in cases["logs"].items():
        actual = golden["logs"].get(name, "<missing>")
        if isinstance(expected_file, dict):
            got = {k: actual.get(k) for k in expected_file} if isinstance(actual, dict) else actual
            expect(f"logs/{name}", got, expected_file)
            continue
        if expected_file is None:
            if not isinstance(actual, dict):
                failures.append(f"logs/{name}: no parse recorded")
            continue
        expected = json.loads((HERE / "inputs" / "logs" / expected_file).read_text(encoding="utf-8"))
        if isinstance(actual, dict):
            # dart_rip_log 0.2.0 adds `source` (byte size, line count, parser,
            # parse time); the hand-written expectations predate it.
            actual = {k: v for k, v in actual.items() if k != "source"}
        if not close_equal(actual, expected, 1e-12):
            keys = sorted(k for k in set(actual) | set(expected) if not close_equal(actual.get(k), expected.get(k), 1e-12)) if isinstance(actual, dict) else []
            failures.append(f"logs/{name}: parse differs from {expected_file} in {keys or 'type'}")

    # Defect detection: hand expectations on counts by type.
    for case in cases["defects"]["expectations"]:
        result = golden["defects"].get(case["input"], {}).get(case["sensitivity"])
        if result is None:
            failures.append(f"defects/{case['input']}/{case['sensitivity']}: missing")
            continue
        counts = {}
        for defect in result["defects"]:
            counts[defect["type"]] = counts.get(defect["type"], 0) + 1
        for kind, rule in case["counts"].items():
            n = counts.get(kind, 0)
            if not (rule["min"] <= n <= rule["max"]):
                failures.append(f"defects/{case['input']}/{case['sensitivity']}: {n} {kind}, expected {rule['min']}..{rule['max']}")
        for near in case.get("near_frames", []):
            if not any(d["type"] == near["type"] and abs(d["sample_index"] - near["frame"]) <= near["within"] for d in result["defects"]):
                failures.append(f"defects/{case['input']}/{case['sensitivity']}: no {near['type']} within {near['within']} frames of {near['frame']}")

    # App probes: what AnalyseRipQualityUseCase actually does.
    for probe in cases["app_probes"]:
        actual = golden["app_probes"].get(probe["id"], {})
        for key, value in probe["expected"].items():
            if key == "ar_url_sample_counts":
                expect(f"app_probes/{probe['id']}.ar_url", actual.get("ar_urls"), [disc_id(value)["url"]])
            elif key == "crc_flags":
                got = actual.get("saved_crcs", [])
                want = []
                for row in value:
                    w = words[row["synthetic"]]
                    want.append({"track_id": row["track_id"], "v1": f"{ar_crc(w, row['first'], row['last'], False):08X}",
                                 "v2": f"{ar_crc(w, row['first'], row['last'], True):08X}"})
                expect(f"app_probes/{probe['id']}.saved_crcs", got, want)
            else:
                expect(f"app_probes/{probe['id']}.{key}", actual.get(key, "<missing>"), value)

    return report(failures)


def report(failures):
    if failures:
        print(f"FAIL: {len(failures)} check(s) failed")
        for message in failures:
            print(f"  - {message}")
        return 1
    print("OK: audio golden fixtures match their oracles")
    return 0


if __name__ == "__main__":
    sys.exit(main())
