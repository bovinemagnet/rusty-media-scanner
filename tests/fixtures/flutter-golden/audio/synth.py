#!/usr/bin/env python3
"""Deterministic synthetic PCM for the audio golden fixtures. Standard library only.

The PCM is regenerated rather than committed. check.py imports this module, and
`python3 synth.py OUT_DIR` writes the same bytes to files for the Flutter
generator.

All PCM is CD format: 44.1 kHz, 16-bit signed, stereo, little-endian, so one
32-bit word is one stereo sample (the unit AccurateRip works in).
"""

import json
import math
import pathlib
import struct
import sys

HERE = pathlib.Path(__file__).resolve().parent


def xorshift_words(count, seed):
    """`count` 32-bit words from xorshift32, so high bits are set and the
    AccurateRip v1 and v2 sums diverge."""
    x = seed & 0xFFFFFFFF or 1
    out = bytearray()
    for _ in range(count):
        x ^= (x << 13) & 0xFFFFFFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFFFFFF
        out += struct.pack("<I", x)
    return bytes(out)


def defect_pcm(spec):
    """A 1 kHz sine with the spec's click, clipping run and dropout injected."""
    rate, frames, amplitude = spec["sample_rate"], spec["frames"], spec["amplitude"]
    left = [int(round(amplitude * math.sin(2 * math.pi * 1000 * i / rate))) for i in range(frames)]
    right = list(left)
    for click in spec["clicks"]:
        left[click["frame"]] = click["value"]
    for run in spec["clipping"]:
        for i in range(run["frame"], run["frame"] + run["length"]):
            left[i] = right[i] = run["value"]
    for run in spec["dropouts"]:
        for i in range(run["frame"], run["frame"] + run["length"]):
            left[i] = right[i] = 0
    return b"".join(struct.pack("<hh", l, r) for l, r in zip(left, right))


def all_pcm(cases):
    """Name -> bytes for every synthetic input declared in cases.json."""
    pcm = {}
    for track in cases["accuraterip"]["tracks"]:
        pcm[f"ar-{track['id']}.pcm"] = xorshift_words(track["samples"], track["seed"])
    for spec in cases["defects"]["synthetic"]:
        pcm[f"defect-{spec['id']}.pcm"] = defect_pcm(spec)
    return pcm


def main():
    out = pathlib.Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    cases = json.loads((HERE / "cases.json").read_text(encoding="utf-8"))
    for name, data in all_pcm(cases).items():
        (out / name).write_bytes(data)
    print(f"wrote {len(all_pcm(cases))} PCM files to {out}")


if __name__ == "__main__":
    main()
