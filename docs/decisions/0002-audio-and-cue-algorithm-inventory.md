# 0002: Audio and CUE algorithm inventory

Status: **proposed**. Evidence is complete for work package P0.5; the licence of the AccurateRip port needs the owner's confirmation (see Open points).
Date: 2026-12-18. Author: Paul Snow.

## Context

P0.5 asks which of MyMediaScanner's algorithms need a Rust port and which can come from a native dependency. The Flutter app does all of its rip handling in pure Dart: five of the six packages below are the repository owner's own, plus code in the app. The owner allowed their Dart code and test files to be copied into this repository (2026-12-18). Third-party material bundled in those packages is excluded.

The behaviour to match is pinned by three golden fixture sets, each checked in CI:

| Fixture | Covers |
| --- | --- |
| `tests/fixtures/flutter-golden/sync/` | Sync merge, conflicts, key case and the `sync_log` wire format |
| `tests/fixtures/flutter-golden/cue/` | `dart_cue`, `planCueTracks`, the GnuDB offsets parser and the CDDB disc ID |
| `tests/fixtures/flutter-golden/audio/` | AccurateRip, FLAC decoding and metadata, rip logs, defect detection, and `AnalyseRipQualityUseCase` |

## Inventory

Line counts are non-blank, non-comment lines of `lib/` in the version MyMediaScanner `456c25d` locks.

| Capability | Flutter source (version, licence, lines) | Used by the app for | Rust approach |
| --- | --- | --- | --- |
| CUE parsing and writing | `dart_cue` 0.1.1, Apache-2.0, 1,051 | Rip scan, track plans | **Port.** The only crate found, `cue` 3.0.1, is GPL-2.0-or-later bindings to libcue, so it is unusable under `deny.toml`. Fix `dart_cue` #10–#13 in the port or follow the upstream fixes |
| CUE track planning, GnuDB offsets, CDDB disc ID | App: `cue_track_planner.dart`, `cue_frame_offsets_parser.dart`, `cddb_disc_id_calculator.dart` | Playback spans, GnuDB lookup | **Port**, using one CUE parser (MyMediaScanner #160) and frame-exact layout (#158, #159) |
| AccurateRip CRC v1/v2, disc ID, URL, dBAR parsing | `dart_accuraterip` 0.0.5, **GPL-3.0**, 408 | Rip verification | **Port** (small, pure arithmetic). Licence: see Open points |
| Rip-log parsing (EAC, XLD; later CUERipper, dBpoweramp, whipper) | `dart_rip_log` 0.2.0, Apache-2.0, 1,531 | Importing ripper verification | **Port**, from the current `main` (`cb6ac26`), which parses all five formats |
| Click, pop, clipping, dropout and DC-offset detection | `audio_defect_detector` 0.4.0, Apache-2.0, 1,275 | Quality analysis when AccurateRip has no data | **Port.** It is a bespoke algorithm with no crate equivalent, and its results must match Flutter |
| FLAC decoding | `dart_flac` 0.0.7, MIT, 1,959 | Checksums, defect detection | **Dependency, decided in P0.4.** Candidates: `claxon` 0.4.3 (Apache-2.0, FLAC only) or `symphonia` 0.6.1 (MPL-2.0, needs a decision here before a `deny.toml` exception). Either must reproduce the decoded-PCM hashes in the audio fixtures |
| FLAC metadata read and write | `dart_metaflac` 0.0.3, Apache-2.0, 3,240 | Scan tags, editing tags, cover art | **Dependency, decided in P0.4.** Candidates: `metaflac` 0.2.8 (MIT) or `lofty` 0.26.0 (MIT OR Apache-2.0). Either must reproduce the tag rules in the audio fixtures |
| Playback, MP3 and other formats | Platform players in Flutter | Playback | P0.4 audio-backend spike |

The crate versions and licences were looked up with `cargo info` on 2026-12-18. No crate has been added to the workspace.

## Rules the ports must keep

The fixture READMEs list the details. The ones most likely to be broken are:
- **AccurateRip:** offsets with no +150, the asymmetric 2939/2940 skip with an absolute multiplier, and v2's high-plus-low sum.
- **`dart_cue` times:** whole milliseconds, rounded down from frames. Rebuilding frames needs round-to-nearest.
- **Text:** Latin-1 (not Windows-1252) fallback for CUE sheets. Rip logs get BOM detection, which the app currently bypasses.
- **Dart semantics:** `int.tryParse` leniency and `String.trim` removing U+FEFF.

## Flutter bugs the port should not copy

| Area | Problem |
| --- | --- |
| GnuDB disc ID | The lookup fails for every scanned CUE album, because the last track of each FILE has no duration (MyMediaScanner #158). It also mis-handles hidden tracks and data tracks (#158, #159) |
| GnuDB CUE parsing | The GnuDB offsets parser disagrees with `dart_cue` (#160) |
| Disc count | `REM DISCNUMBER` is stored as the disc count (#161) |
| Sync push | The push may send columns the server lacks (#157, unconfirmed) |
| Quality analysis | Filed as MyMediaScanner #163–#166; listed in `tests/fixtures/flutter-golden/audio/README.md`. CUE single-image rips are analysed as whole images. UTF-16 EAC logs are silently ignored. Multi-disc albums are treated as one disc. Non-CD formats are described to the detector as 44.1 kHz stereo |

Where the Rust port fixes one of these, the fix needs a test that pins the corrected behaviour, and a note that it deliberately differs from Flutter (PRD §10: match Flutter as closely as possible and record unavoidable differences).

## Open points

1. **Licence of the AccurateRip port.**
   - `dart_accuraterip` is GPL-3.0. Its CRC behaviour was written by consulting whipper (GPL-3.0) and CUETools.NET as reference implementations, and its test response is redistributed from whipper.
   - The algorithm itself is widely documented and reimplemented, and the owner may license their own Dart code as they choose.
   - Proposed: write the Rust module from the algorithm, with the owner's Dart code as reference, under the repository's Apache-2.0 licence. Keep the whipper response out, and verify against `check.py`'s independent oracle.
   - The owner deferred this on 2026-12-18; it must be decided before the port starts. If they decline, the module goes in a separate GPL-3.0 crate, which would make any binary that links it GPL-3.0.
2. **FLAC decoder and metadata crates.** Chosen in the P0.4 audio spike against the fixture hashes: `symphonia` (MPL-2.0, accepted by the owner on 2026-12-18, recorded in 0001) with `lofty` for tags; see record 0003.
3. **Upstream fixes.** Port from the libraries' current `main`, not the versions the app locks. Then report to the app the behaviour changes that the fixtures show.
   - `dart_rip_log`'s `main` (`cb6ac26`) parses the CUERipper, dBpoweramp and whipper samples exactly as their expected JSON says. I checked this on 2026-12-18.
   - Its EAC output differs from 0.2.0 (commit `4b12ab5`): the AccurateRip v2 CRC is no longer reported, the summary keeps every summary line, and the integrity hash is read at full length.
   - The audio fixture pins 0.2.0, because that is what the app runs. A port from `main` re-baselines against `main`'s expected JSON.

## Consequences

- No audio or CUE crate is added in Phase 0. The ports start with Phase 6, in the planned `media` crate.
- The three fixture sets are the acceptance tests for those ports.
