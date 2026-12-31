#!/usr/bin/env python3
"""Measures PRD N02-N06 in the real window of a release build (macOS desktop session).

    python3 tests/performance/measure.py [--json FILE] [--any-load] [--only JOB]

It makes libraries of 10,000 and 100,000 made-up items in a temporary folder, opens the window on
them and prints the figures. Leave the computer alone meanwhile, with the window in view. Nothing
runs side by side, because that would change the times. The rules for reading the figures are in
docs/decisions/0005-phase-2-collection.md, items 19, 21, 22 and 24. No cover is
fetched from the internet: the measuring build reads made-up ones from the temporary folder.
"""

import argparse
import json
import math
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FRAME_US = 1_000_000 / 60
LAUNCHES = 20
CANCELLED = 40
SCROLLS = ("scroll table 60", "scroll table 1500", "scroll grid 60", "scroll grid 1500")
CANCELS = ("cancel import", "cancel restore", "cancel backup")
COVERS = tuple(f"scroll grid {step}, {kind} covers" for kind in ("cached", "missing")
               for step in (60, 1500))
JOBS = ("launch", *SCROLLS, "search", *CANCELS, *COVERS)


def percentile(samples, percent):
    """Nearest rank, so the answer is always a time that was measured."""
    ordered = sorted(samples)
    return ordered[max(math.ceil(len(ordered) * percent / 100), 1) - 1]


def spread(times_us):
    return {
        "n": len(times_us),
        "p50": round(percentile(times_us, 50) / 1000, 1),
        "p95": round(percentile(times_us, 95) / 1000, 1),
        "max": round(max(times_us) / 1000, 1),
    }


def scroll_result(report):
    """N04: the share of frames whose work fits 1/60 s, and the share shown without a missed refresh."""
    work, intervals = report["work_us"], report["interval_us"]
    refresh = report["refresh_us"] or FRAME_US
    frames = len(intervals) + 1
    void = []
    # Ten seconds of a visible, scrolling window; a hidden one draws little and would pass.
    if frames < 0.8 * 10_000_000 / max(refresh, FRAME_US):
        void.append(f"only {frames} frames in ten seconds")
    if report["moves"] < 0.5 * frames:
        void.append(f"the list moved on only {report['moves']} of {frames} frames")
    if len(work) < 0.95 * frames:
        void.append(f"only {len(work)} of {frames} frames have a work time")
    share = lambda good, of: round(100 * sum(good) / max(len(of), 1), 1)
    return {
        "void": void,
        "frames": frames,
        "within_budget": share((us <= FRAME_US for us in work), work),
        "on_time": share((us <= 1.5 * refresh for us in intervals), intervals),
        "work_ms": spread(work),
        "draw_ms": spread(report["draw_us"]),
        "interval_ms": spread(intervals),
    }


def covers_result(report, job):
    """N04 and N05: what the cards had, and whether the run did what it is about."""
    cards, covered, fetched = report["cards"], report["covered"], report["fetched"]
    peak = report["covers_peak_bytes"]
    void = []
    if not job.endswith("covers"):
        if cards or fetched or peak:
            void.append("covers were wanted, fetched or held while they were off")
    else:
        if ("cached" in job) == bool(fetched):
            void.append(f"{fetched} covers were fetched")
        if not peak:
            void.append("no cover was loaded")
        # At 1,500 pixels a frame a cover mostly comes too late to be drawn.
        if "grid 60" in job and covered < (0.5 * cards if "cached" in job else 1):
            void.append(f"only {covered} of {cards} cards had their cover")
    return {
        "void": void,
        "cards_with_a_cover": round(100 * covered / max(cards, 1), 1),
        "fetched": fetched,
        "covers_peak_mib": round(peak / 2**20, 1),
    }


def check_found(report):
    """A fast wrong answer is no result: each change must have shown the rows it should."""
    rows = report["rows"]
    for name, found in zip(report["results"], report["found"], strict=True):
        if name in ("every item", "cleared", "all types", "any tag", "by title"):
            good = found == rows
        elif name == "nothing":
            good = found == 0
        else:
            good = 0 < found < rows
        assert good, f"{name}: {found} of {rows} rows"


def cancel_result(report):
    """N06: the longest that a job went on once it was cancelled, and how far in that was."""
    late = [(late, at) for late, at in zip(report["late_us"], report["at_us"], strict=True)
            if late is not None]
    # Near its end a job may finish first; anywhere else that would leave a part untried.
    assert len(late) >= 0.9 * len(report["at_us"]), f"only {len(late)} were cancelled"
    worst, at = max(late)
    return {
        "whole_ms": round(report["whole_us"] / 1000, 1),
        "n": len(late),
        "worst_ms": round(worst / 1000, 1),
        "worst_at_percent": round(100 * at / report["whole_us"]),
    }


def app(binary, folder, job):
    """Runs one job; its report, when it was started, its peak memory in MiB."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTY_MEDIA_")}
    env["RUSTY_MEDIA_MEASURE"] = job
    started = time.time()
    done = subprocess.run(
        ["/usr/bin/time", "-l", binary, "--data-dir", folder],
        env=env, capture_output=True, text=True, timeout=1800,
    )
    if done.returncode:
        # Without the figures that `time` adds at the end.
        said = re.split(r"\n *[\d.]+ real ", done.stderr)[0]
        sys.exit(f"{job}: exit {done.returncode}\n{said[-2000:]}")
    peak = {
        name: round(int(re.search(rf"(\d+)\s+{line}", done.stderr)[1]) / 2**20)
        for name, line in (("rss", "maximum resident set size"), ("footprint", "peak memory footprint"))
    }
    return json.loads(done.stdout), started, peak


def show_covers(folder, show):
    settings = {"window_width": 1536, "window_height": 1096, "show_covers": show}
    (folder / "settings.json").write_text(json.dumps({"version": 1, "settings": settings}))


def scroll(binary, folder, job):
    report, _, peak = app(binary, folder, job.split(",")[0])
    frames, covers = scroll_result(report), covers_result(report, job)
    return frames | covers | {"void": frames["void"] + covers["void"], "peak_mib": peak}


def main():
    options = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    options.add_argument("--json", type=Path, help="also write the figures here")
    options.add_argument("--any-load", action="store_true", help="measure on a busy computer")
    options.add_argument("--only", default="", metavar="JOB",
                         help='only the jobs with this in their name, such as "cancel backup"')
    parser, options = options, options.parse_args()
    if not any(options.only in job for job in JOBS):
        parser.error(f"no job has {options.only!r} in its name: {', '.join(JOBS)}")

    target = ROOT / "target"
    # Its own folder: the ordinary release build stays as it was.
    subprocess.run(
        ["cargo", "build", "--release", "--offline", "-p", "rusty-media-scanner",
         "--features", "measure", "--target-dir", target / "measure"],
        cwd=ROOT, check=True,
    )
    subprocess.run(
        ["cargo", "build", "--release", "--offline", "-p", "scanner-storage",
         "--example", "make_library", "--target-dir", target / "measure"],
        cwd=ROOT, check=True,
    )
    maker = target / "measure" / "release" / "examples" / "make_library"
    binary = target / "measure" / "release" / "rusty-media-scanner"
    said = lambda *command: subprocess.run(
        command, cwd=ROOT, capture_output=True, text=True).stdout.strip()
    figures = {
        "at": datetime.now().astimezone().isoformat(timespec="seconds"),
        "commit": said("git", "rev-parse", "--short", "HEAD")
        + (" with changes" if said("git", "status", "--porcelain") else ""),
        "computer": said("sysctl", "-n", "machdep.cpu.brand_string"),
        "macos": platform.mac_ver()[0],
    }
    with tempfile.TemporaryDirectory(prefix="rms-measure-") as tmp:
        libraries = {count: Path(tmp) / str(count) for count in (10_000, 100_000)}
        # Nothing is timed yet, so these two can run together.
        with ThreadPoolExecutor() as pool:
            list(pool.map(
                lambda made: subprocess.run([maker, made[1], str(made[0])], check=True),
                libraries.items()))
        # Launches read the settings too. The size is the one the first figures were taken at.
        for folder in libraries.values():
            show_covers(folder, False)
        if any(options.only in job for job in COVERS):
            made = libraries[10_000]
            subprocess.run([binary, "--data-dir", made], check=True, stdout=subprocess.DEVNULL,
                           env=os.environ | {"RUSTY_MEDIA_MEASURE": "covers"})
            (made / "covers").rename(made / "covers-made")
        time.sleep(3)
        # The second sample covers the two seconds since the first.
        idle = float(re.findall(r"([\d.]+)% idle", said("top", "-l", "2", "-s", "2", "-n", "0"))[-1])
        figures["idle_percent"] = idle
        if idle < 75 and not options.any_load:
            sys.exit(f"the computer is busy ({idle}% idle); try again later, or use --any-load")
        for count, folder in libraries.items():
            figures[str(count)] = measure(binary, folder, count, options.only)
    print(json.dumps(figures, indent=2))
    if options.json:
        options.json.write_text(json.dumps(figures, indent=2) + "\n")
    void = [f"{job}: {why}" for job, result in figures["10000"].items()
            if job.startswith("scroll") for why in result["void"]]
    if void:
        sys.exit("not a valid run: " + "; ".join(void))


def measure(binary, folder, count, only=""):
    result = {}
    if only in "launch":
        launches, peaks = [], []
        # The first launch reads the new files; it is not one of the sample.
        for ix in range(LAUNCHES + 1 if count == 10_000 else 6):
            report, started, peak = app(binary, folder, "launch")
            assert report["rows"] == count, report
            if ix:
                launches.append((report["usable_at"] - started) * 1_000_000)
                peaks.append(peak)
        result["window"], result["active"] = report["window"], report["active"]
        result["launch_ms"] = spread(launches)
        result["launch_peak_mib"] = max(peaks, key=lambda peak: peak["rss"])
    # 60 pixels a frame is a brisk scroll; 1,500 replaces most of the window every frame.
    for job in SCROLLS:
        if only in job and count == 10_000:
            result[job] = scroll(binary, folder, job)
    if only in "search":
        report, _, peak = app(binary, folder, "search")
        check_found(report)
        every = [us for times in report["results"].values() for us in times]
        result["search_ms"] = {"all": spread(every)} | {
            name: spread(times) for name, times in report["results"].items()
        }
        result["typed_ms"] = spread(report["typed_us"])
        result["tagged_ms"] = spread(report["tagged_us"])
        result["search_peak_mib"] = peak
    for job in CANCELS:
        if only in job:
            report, _, peak = app(binary, folder, f"{job} {CANCELLED}")
            result[job] = cancel_result(report) | {"peak_mib": peak}
    # Last, so that everything else is measured with covers off.
    for job in COVERS:
        if only in job and count == 10_000:
            shutil.rmtree(folder / "covers", ignore_errors=True)
            if "cached" in job:
                shutil.copytree(folder / "covers-made", folder / "covers")
            show_covers(folder, True)
            result[job] = scroll(binary, folder, job)
            show_covers(folder, False)
    return result


if __name__ == "__main__":
    main()
