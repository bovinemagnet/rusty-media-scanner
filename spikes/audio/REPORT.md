# Audio backend spike: generated report (2026-12-18)

Produced by `cargo run --release -- ../.. <scratch>` after `python3 make_source.py <scratch>/long.wav`, `flac -8` and `lame -V2` (see the README). Apple M4 Pro, macOS 27.2.1, release build.

## FLAC decoding against the audio golden fixtures (16-bit output by the app's shift rule)

| File | Expected | claxon | symphonia |
| --- | --- | --- | --- |
| `app-with_tags.flac` | error | error, as the app (`Ill-formed FLAC stream: invalid frame header, encountered reserved value`) | error, as the app (`unexpected end of file`) |
| `dart_flac-mono_32_48000.flac` | sha256 c28dd441a4fb… | **error** `Ill-formed FLAC stream: invalid frame header, encountered reserved value` | match |
| `dart_flac-mono_8_16000.flac` | sha256 0830097a8cfe… | match | match |
| `dart_flac-noise_16_44100.flac` | sha256 3debd507bc44… | match | match |
| `dart_flac-stereo_16_44100.flac` | sha256 7efc8429ff1b… | match | match |
| `dart_flac-stereo_20_44100.flac` | sha256 bf8ef85f51a6… | match | match |
| `dart_flac-stereo_24_96000.flac` | sha256 108eda02c867… | match | match |
| `dart_flac-surround_16_44100.flac` | sha256 a4c34ac08cef… | match | match |
| `detector-sine_16_mono.flac` | 4000 bytes | match | match |
| `detector-sine_24_stereo.flac` | 8000 bytes | match | match |
| `detector-sine_clean_16_stereo.flac` | 8000 bytes | match | match |
| `detector-sine_click_16_stereo.flac` | 8000 bytes | match | match |

## 60 s CD-format FLAC (flac -8): decoded PCM against the source WAV

- claxon: identical (64 ms); symphonia: identical (44 ms).

## Sample-accurate seeking with symphonia (`long.flac`, pre-roll 0 frames)

| Target frame | First packet pts | Frames compared | Result |
| --- | --- | --- | --- |
| 0 | 0 | 4096 | sample-exact |
| 588 | 0 | 4096 | sample-exact |
| 139356 | 139264 | 4096 | sample-exact |
| 4096 | 4096 | 4096 | sample-exact |
| 4097 | 4096 | 4096 | sample-exact |
| 793212 | 790528 | 4096 | sample-exact |
| 1323000 | 1318912 | 4096 | sample-exact |
| 1234507 | 1232896 | 4096 | sample-exact |
| 2643060 | 2641920 | 2940 | sample-exact |

## Sample-accurate seeking with symphonia (`long.mp3`, pre-roll 0 frames)

| Target frame | First packet pts | Frames compared | Result |
| --- | --- | --- | --- |
| 0 | 0 | 4096 | sample-exact |
| 588 | 0 | 4096 | sample-exact |
| 139356 | 137135 | 4096 | sample-exact |
| 4096 | 2351 | 4096 | **differs**: max 5620; within ±1 from frame 380 |
| 4097 | 2351 | 4096 | **differs**: max 5620; within ±1 from frame 379 |
| 793212 | 791471 | 4096 | **differs**: max 6864; within ±1 from frame 398 |
| 1323000 | 1321391 | 4096 | **differs**: max 8646; within ±1 from frame 531 |
| 1234507 | 1232687 | 4096 | **differs**: max 3624; within ±1 from frame 310 |
| 2643060 | 2641583 | 2940 | **differs**: max 8863; within ±1 from frame 648 |

## Sample-accurate seeking with symphonia (`long.mp3`, pre-roll 2304 frames)

| Target frame | First packet pts | Frames compared | Result |
| --- | --- | --- | --- |
| 0 | 0 | 4096 | sample-exact |
| 588 | 0 | 4096 | sample-exact |
| 139356 | 134831 | 4096 | sample-exact |
| 4096 | 47 | 4096 | sample-exact |
| 4097 | 47 | 4096 | sample-exact |
| 793212 | 789167 | 4096 | sample-exact |
| 1323000 | 1319087 | 4096 | sample-exact |
| 1234507 | 1230383 | 4096 | sample-exact |
| 2643060 | 2639279 | 2940 | sample-exact |

## MP3 decoding: symphonia against mpg123 (reference) on a 60 s LAME -V2 encode

- Frames: symphonia 2646000, mpg123 2646000 (44100 Hz, 2 channels).
- Best alignment: symphonia sample i = mpg123 sample i+0; maximum absolute difference 1 (16-bit units) over 5292000 samples.

## ReplayGain tags: lofty and claxon against metaflac (60 s source)

| Tag | metaflac | claxon | lofty |
| --- | --- | --- | --- |
| `REPLAYGAIN_TRACK_GAIN` | `-7.18 dB` | `-7.18 dB` (same) | `-7.18 dB` (same) |
| `REPLAYGAIN_TRACK_PEAK` | `0.54800415` | `0.54800415` (same) | `0.54800415` (same) |
| `REPLAYGAIN_ALBUM_GAIN` | `-7.18 dB` | `-7.18 dB` (same) | `-7.18 dB` (same) |
| `REPLAYGAIN_ALBUM_PEAK` | `0.54800415` | `0.54800415` (same) | `0.54800415` (same) |

## Output device (cpal; nothing is played)

- Host `CoreAudio`; 7 output devices; default output has the config 48000 Hz, 2 channels, F32 (name withheld: `15` characters).

