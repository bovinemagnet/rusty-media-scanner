# Audio golden fixtures

These fixtures pin MyMediaScanner's audio-verification stack, which the Rust rip-quality port (Phase 6) must reproduce or deliberately fix. They cover the five Dart packages and the use case that drives them:

| Area | Code (version locked by MyMediaScanner `456c25d`) |
| --- | --- |
| AccurateRip CRC v1/v2, disc ID, URL, dBAR parsing and matching | `dart_accuraterip` 0.0.5 |
| FLAC decoding as the app does it (16-bit output) | `dart_flac` 0.0.7 through the app's `FlacDecoder` |
| FLAC metadata as the app reads it | `dart_metaflac` 0.0.3 through the app's `FlacReader.readMetadata` |
| Rip-log parsing | `dart_rip_log` 0.2.0 `parseRipLogFile` |
| Click, pop, clipping and dropout detection | `audio_defect_detector` 0.4.0 `analysePcm` |
| How the app combines them | `AnalyseRipQualityUseCase`, run with recording fakes |

| File | Purpose |
| --- | --- |
| `synth.py` | Deterministic synthetic CD PCM. It is regenerated rather than committed, and `cases.json` pins its SHA-256 |
| `inputs/flac/` | 12 FLAC files (see Provenance) |
| `inputs/logs/` | 10 rip logs and the library author's `.expected.json` files |
| `cases.json` | Inputs, SHA-256 of every input, hand-built dBAR responses and hand-derived expectations |
| `golden.json` | What Flutter returned, written by `generator/audio_golden_test.dart` |
| `check.py` | The check, standard-library Python only |

```sh
python3 tests/fixtures/flutter-golden/audio/check.py
```

## Oracles

`check.py` doesn't trust `golden.json`; it compares each part with something independent:

| Part | Oracle |
| --- | --- |
| AccurateRip CRCs, disc IDs and URLs | Recomputed in Python from the published algorithm on the synthetic PCM. 16 CRC cases (4 tracks × first/last flags, at least one where v1 ≠ v2) and 3 disc IDs |
| dBAR parsing and matching | Four responses built by hand: two pressings, a truncated second chunk, a short header, and empty. The expected structure follows from how they were built |
| FLAC decoding | SHA-256 of the PCM given to the reference `flac` encoder in `dart_flac`'s `generate.sh`, converted to 16-bit by an arithmetic shift (8-bit `<< 8`; 20-, 24- and 32-bit `>> (bps − 16)`). All 7 `dart_flac` files match; the other decodable files are characterisation |
| Rip logs | The `.expected.json` files that `dart_rip_log`'s author wrote by hand. The `source` block that 0.2.0 adds is excluded |
| Defect detection | Counts by type, and positions within a tolerance, for the synthetic sine with an injected click, clipping run and dropout, a clean sine, and the detector's own click/clean FLACs. Everything else in `defects` is characterisation: a port should match counts, types, channels and sample indices exactly, and confidences and amplitudes to 1e-9 |
| App probes | Hand-derived from reading `AnalyseRipQualityUseCase`. All five matched on the first run |

The check was written red first. To check it isn't vacuous, I changed seven things in a copy, and each was reported:
- a v2 CRC bit;
- a URL shard;
- a decoded hash;
- a log peak level;
- a probe update;
- a removed dropout;
- one constant in `synth.py`.

The generator's output is byte-identical across runs, and contains no machine paths.

Two of my expectations were wrong before the generator ran; their notes in `cases.json` record the corrections:
- `app-with_tags.flac` has no audio frames, so it can't be decoded.
- I guessed the format names for the three newer log samples (they turned out to be right).

## Provenance

| Inputs | Source |
| --- | --- |
| `dart_flac-{mono_8_16000,noise_16_44100,stereo_16_44100,stereo_24_96000}.flac` | `dart_flac` tag `v0.0.7`. `stereo_16_44100` is byte-identical to MyMediaScanner's `test/fixtures/decode_stereo_16_44100.flac` |
| `dart_flac-{mono_32_48000,stereo_20_44100,surround_16_44100}.flac` | `dart_flac` `3cde03e`, added after 0.0.7 |
| `detector-*.flac` | `audio_defect_detector` (repository `dart_pop_n_click`) tag `v0.4.0` |
| `app-with_tags.flac` | MyMediaScanner `test/fixtures/with_tags.flac` |
| `eac_*.log`, `xld_sample.log` and their `.expected.json` | `dart_rip_log` tag `v0.2.0`. They are synthetic logs ("Test Artist / Test Album") |
| `cueripper*`, `dbpoweramp_sample`, `whipper_sample` | `dart_rip_log` `cb6ac26`, added after 0.2.0 |
| `eac_sample_utf16le.log` | `eac_sample.log` re-encoded as UTF-16 LE with a BOM and CRLF, which is how EAC writes logs |

All of these are the repository owner's own work. **Nothing from whipper is included.** `dart_accuraterip`'s test response `dBAR-002-…bin` is redistributed from whipper under GPL-3.0, so this fixture uses hand-built responses instead.

The golden output was generated on 2026-12-18 from MyMediaScanner `456c25d` in a scratch clone:

```sh
python3 synth.py /tmp/pcm
cp generator/audio_golden_test.dart <clone>/test/zz_audio_golden_test.dart
cd <clone> && AUDIO_FIXTURES=/abs/tests/fixtures/flutter-golden/audio PCM_DIR=/tmp/pcm \
  WORK_DIR=/tmp/audio-work flutter test test/zz_audio_golden_test.dart
```

## Behaviour a Rust port must reproduce, or fix knowingly

**AccurateRip CRC**
- Computed over 32-bit stereo samples, with 1-based positions as the multiplier.
- The first track starts at position 2940, so it skips 2939 samples. The last track drops its final 2940 samples. Skipped samples still advance the multiplier.
- v2 adds the high and low halves of each 64-bit product.
- A trailing partial sample (length not a multiple of 4) is ignored.

**AccurateRip disc ID**
- Track offsets start at 0, with **no +150**. Offsets are `samples ~/ 588`, so a sample count that isn't a whole number of sectors is truncated.
- `disc_id2` counts a zero offset as 1.
- The CDDB part adds 150.
- The URL shards by the low three hex digits of `disc_id1`, reversed.

**dBAR matching**
- Each chunk is a track count, 12 header bytes (ignored), then 9 bytes per track. A partial chunk is dropped.
- An entry matches when its CRC equals the computed v1 **or** v2, and the first matching entry wins.
- The trailing 4 bytes are the 450-frame CRC, not a v2 CRC.

**FLAC decoding**
- The app always decodes to 16-bit, by an arithmetic shift with no dithering, at the file's own sample rate and channel count.

**FLAC tags**
- The first value of a repeated tag wins (`putIfAbsent`).
- Numeric tags use `int.tryParse`, so `3/12` gives no track number.
- Duration is `total_samples * 1000 ~/ sample_rate`.

**Rip logs**
- `parseRipLogFile` detects UTF-16 LE/BE and UTF-8 BOMs and falls back to Latin-1.
- 0.2.0 recognises CUERipper, dBpoweramp and whipper logs but extracts no tracks from them.

## Bugs found in MyMediaScanner's `AnalyseRipQualityUseCase`

Filed as MyMediaScanner #163 (CUE single image), #164 (UTF-16 EAC logs), #165 (multi-disc) and #166 (non-CD formats). The app probes show these. Each one is pinned in `app_probes` in `cases.json`.

1. **CUE single-image rips are analysed as whole images** (`cue-single-image`). Every CUE track's `filePath` is the image, and the use case ignores `startMs`/`endMs`. As a result:
   - each track reads the image's sample count, so the AccurateRip disc ID is built from `[N, N, N]`;
   - each track decodes the whole image, then checksums it and scans it for defects.

   AccurateRip can never verify such a rip.
2. **EAC logs are ignored** (`eac-log-utf16`). The use case reads logs with `File.readAsString`, which is strict UTF-8, instead of `dart_rip_log`'s `parseRipLogFile`, which detects the BOM. Real EAC logs are UTF-16 LE, so the decode error is swallowed and the log silently skipped. The same log saved as UTF-8 marks track 1 verified (`eac-log-utf8`).
3. **Multi-disc albums are treated as one disc** (`multi-disc`):
   - one AccurateRip disc ID is built over every disc's tracks;
   - the first-track and last-track skips apply only at the album's ends;
   - disc 2's tracks are compared with the response's tracks 1 and 2 by track number.
4. **Non-CD formats are mis-described to the detector** (`non-cd-formats`). Defect detection is always told 44.1 kHz/16-bit stereo, so:
   - a mono file is read as stereo pairs;
   - an 8 kHz or 96 kHz file gets offsets scaled wrongly.

   Non-CD sample counts are also used to build an AccurateRip disc ID.

The app also locks library versions that predate fixes now on their `main` branches:
- `dart_accuraterip` after 0.0.5 copes with byte views that don't start on a 4-byte boundary.
- `dart_rip_log` after 0.2.0 parses CUERipper, dBpoweramp and whipper logs.

## Known gaps

- Real AccurateRip responses and real rips. A real-world AccurateRip check needs a CD rip with a confirmed database entry.
- The `audio_defect_detector` file decoders (WAV, AIFF, FLAC) that the app doesn't use.
- MP3 and other formats.
- Writing FLAC metadata (`MetaflacWriter`).
