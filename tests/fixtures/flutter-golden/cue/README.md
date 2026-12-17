# CUE golden fixtures

Golden outputs for CUE sheet handling, which the Rust rip-library port (Phase 6) must reproduce or deliberately fix. Three surfaces are pinned separately, because the Flutter app parses a CUE sheet twice and the two parsers disagree:

| Surface | Code | Used for |
| --- | --- | --- |
| `dart_cue` 0.1.1 | `parseCueFile` → `parseCueBytes`, `parseCueSheetWithDiagnostics`, `toCueString`, `parseMsf`, `formatMsf` | Rip-library scan |
| `planCueTracks` | MyMediaScanner `lib/domain/services/cue_track_planner.dart` | One playable span per track |
| GnuDB path | `CueFrameOffsetsParser.parseFile`, `LookupGnudbForRipUseCase`, `CddbDiscIdCalculator` | CDDB disc ID |

| File | Purpose |
| --- | --- |
| `inputs/` | 20 CUE sheets. `.gitattributes` (`* -text`) keeps their bytes exact, and each SHA-256 is recorded in `cases.json` |
| `cases.json` | Expectations per input (plan, GnuDB offsets, diagnostics, selected sheet fields, writer round trip), every `ff` of `parseMsf`/`formatMsf`, odd MSF strings, and disc ID cases |
| `golden.json` | What Flutter returned. Also includes the full `toJson` of each sheet, per-track start and end ms, and `toCueString` output (characterisation only, not hand-derived) |
| `check.py` | The check, standard-library Python only |

```sh
python3 tests/fixtures/flutter-golden/cue/check.py
```

`check.py` requires every expectation in `cases.json` to equal `golden.json` exactly, keeping int, float and null distinct. It also checks the input bytes. CI runs it in the "Fixtures" job. It was written red first. I checked it isn't vacuous by changing five values in a copy (an end ms, an int turned into a float, an issue line, a disc ID, and the CRLF line endings of an input); each was reported.

## Provenance

| Inputs | Source |
| --- | --- |
| `cdrdao.cue`, `eac.cue`, `hidden_track.cue`, `multi_file.cue` | `dart_cue` `test/fixtures/` at `222fdc6` (tag `v0.1.1`; its `lib/` is identical to the pub.dev 0.1.1 package that MyMediaScanner locks) |
| `app-sample.cue` | MyMediaScanner `test/fixtures/gnudb/sample.cue` |
| The rest | Hand-written |

All of them are the repository owner's own work. The golden output was generated on 2026-12-18 from MyMediaScanner `456c25d7109b6e942a7149f61df3af2cb9e23705` in a scratch clone:

```sh
cp generator/cue_golden_test.dart <clone>/test/zz_cue_golden_test.dart
cd <clone> && CUE_FIXTURES=/abs/tests/fixtures/flutter-golden/cue flutter test test/zz_cue_golden_test.dart
```

The disc ID cases drive the real `LookupGnudbForRipUseCase` with mocked GnuDB, cache and repository. They capture the `query` arguments, so the private `_buildLayout` is exercised rather than re-implemented. Track durations are explicit inputs, because a CUE sheet doesn't give the lead-out.

I wrote every expectation before the generator ran. One was wrong: `data-tracks-audio-only` (see below). Its note in `cases.json` records the correction. The rest matched on the first run.

Diagnostic text (`line`, `severity`, `message`) is pinned in `dart_cue` 0.1.1's wording. A port may reword the messages, but should keep the line numbers and which conditions are reported. Diagnostics are recorded only for inputs that decode as UTF-8 (`issues: null` otherwise), because `dart_cue` has no diagnostics entry point that takes bytes.

## Behaviour a Rust port must reproduce, or fix knowingly

**Units**
- `dart_cue` stores times as whole milliseconds: `ms = mm*60000 + ss*1000 + floor(ff*1000/75)`. Seconds above 59 and frames above 74 are rejected.
- `formatMsf` rounds back to the nearest frame, so all 75 frame values round-trip.
- The GnuDB parser keeps exact frames, with no range check (`03:60:00` becomes 18000 frames).
- `parseMsf` uses Dart's `int.tryParse`, which accepts `0x10`, `+1` and surrounding spaces (`00:00:0x10` gives 213 ms).

**Text**
- **BOM:** UTF-8 and UTF-16 LE BOMs are honoured and tested. UTF-16 BE is handled in the code but has no fixture.
- **No BOM:** invalid UTF-8 falls back to **Latin-1, not Windows-1252**, so byte 0x92 becomes U+0092.
- **Whitespace:** Dart's `String.trim` strips U+FEFF; Rust's `str::trim` does not.
- **Keywords and line endings:** `dart_cue` keywords are case-insensitive, and CR, LF and CRLF are all accepted.

**Structure**
- A track's end is the next track's `INDEX 01` *in the same FILE*, or null. A track with no valid `INDEX 01` has a null start, and the previous track gets a null end.
- An end can come before its start (`malformed.cue`, track 2).
- `planCueTracks` keeps data tracks. `REM DISCNUMBER` gives the disc, defaulting to 1 when absent or not an integer (`1/2`).
- Paths are `normalize(join(cueDir, filename))` with POSIX rules. Windows path handling is **not** covered by these fixtures.

**The two parsers disagree**

| Input | `dart_cue` | GnuDB `CueFrameOffsetsParser` |
| --- | --- | --- |
| Lowercase keywords | Parsed | No tracks |
| CR-only line endings | Parsed | No tracks |
| Latin-1 or UTF-16 file | Parsed | `FileSystemException` (strict UTF-8) |
| `FILE "a b.wav"` (no type) | Filename `"a` | `a b.wav` |
| `FILE bare.wav` (no type) | Line ignored, empty filename | `bare.wav` |
| Data tracks | Kept | Dropped |
| Duplicate `INDEX 01` | Later value, with a warning | Later value |
| Track before any `FILE` | Empty filename | `FormatException` |

A Rust port should have one parser, so it has to choose. Where it differs from Flutter, record the decision in an ADR.

## Bugs found

**`dart_cue`** (filed):

| Issue | Problem |
| --- | --- |
| [#10](https://github.com/bovinemagnet/dart_cue/issues/10) | EAC "gaps appended (noncompliant)" multi-file sheets lose every `INDEX 01` that follows a `FILE` line (`eac-noncompliant-gaps.cue`). The GnuDB parser throws on the same sheet. |
| [#11](https://github.com/bovinemagnet/dart_cue/issues/11) | `FILE` without a type token is mis-parsed. |
| [#12](https://github.com/bovinemagnet/dart_cue/issues/12) | The fallback should be Windows-1252. |
| [#13](https://github.com/bovinemagnet/dart_cue/issues/13) | `parseMsf` is too lenient. |

**MyMediaScanner app** (filed):

| Issue | Problem |
| --- | --- |
| [#158](https://github.com/bovinemagnet/MyMediaScanner/issues/158) | **CUE track durations.** The scan leaves the last track of every FILE with a null duration, so the GnuDB lookup, which only runs for CUE albums, rejects every scanned CUE album. I confirmed this by running `ScanRipLibraryUseCase`: a single image gives `200000, 200000, null`, and one file per track gives all null. The same issue covers the hidden-track lead-out (`hidden-track`) and the frames lost in the ms round trip. |
| [#159](https://github.com/bovinemagnet/MyMediaScanner/issues/159) | **Data tracks first** (`data-tracks-audio-only`). The lead-out `150 + sum(audio durations)` lands before the last audio offset, so `CddbDiscIdCalculator` throws `ArgumentError`. The use case doesn't catch it. The provider's bare `catch` does, and the user sees the raw "Invalid argument" text instead of a `GnudbLookupError` message. |
| [#160](https://github.com/bovinemagnet/MyMediaScanner/issues/160) | **Two parsers.** The GnuDB parser fails on sheets that `dart_cue` accepts (see the table above). |
| [#161](https://github.com/bovinemagnet/MyMediaScanner/issues/161) | **Disc count.** The rip scan stores `REM DISCNUMBER` as the disc count. Found by reading the code only. |

## Known gaps

- Windows path semantics.
- Diagnostics for non-UTF-8 inputs.
- The rip scanner's choice of one CUE per directory (`putIfAbsent`, so file-system order decides).
- How the scan fills the last track's duration of each file.
