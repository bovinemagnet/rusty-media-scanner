# 0003: Phase 0 native spikes (P0.4)

Status: **proposed**. The automatable spikes are done. The folder grant, camera, packaged keychain and a physical audio unplug need a person or a signing identity (see Gap list).
Date: 2026-12-18. Author: Paul Snow.

## Context

P0.4 asks for evidence that Rust can reach the native features MyMediaScanner uses on macOS:
- packaged keychain access;
- a persistent folder grant;
- camera frame capture;
- Vision OCR;
- an audio backend covering FLAC/MP3, CUE seeking, ReplayGain and device interruption.

The Phase 0 exit gate asks for "native feature results and an actionable gap list", so each spike records a result even where the capability could not be proven here.

Each spike is a standalone Cargo package under `spikes/`, with its own `[workspace]`. None joins the app's dependency graph, its `unsafe_code` lint or `deny.toml`. Each has a README with the reproduction commands and a `REPORT.md` with the recorded output.

The reference machine is an Apple M4 Pro running macOS 27.2.1. It has no code-signing identity (`security find-identity -v -p codesigning` reports 0), and its only cameras are virtual (Elgato, OBS).

## Flutter baseline (MyMediaScanner `456c25d`)

| Capability | Flutter implementation |
| --- | --- |
| Secrets | `flutter_secure_storage` 10.3.1 with `flutter_secure_storage_darwin` 0.3.2. Generic passwords in the data-protection keychain (`usesDataProtectionKeychain` defaults to true); service `flutter_secure_storage_service`; account = key |
| Library folder | Sandboxed app (`app-sandbox`, `files.user-selected.read-write`). A security-scoped bookmark, base64-encoded in preferences under `rip_library_bookmark`, created and resolved with `.withSecurityScope` in `MainFlutterWindow.swift` |
| OCR | `VNRecognizeTextRequest`, `.accurate`, language correction on, no `recognitionLanguages`. The image is loaded through `NSImage`. Observations are sorted by bounding-box area |
| Camera and barcodes | `camera` 0.11.4 and `mobile_scanner` 7.5.1 |
| Playback | `just_audio` 0.9.46 on the `media_kit` 1.2.6 (libmpv) backend. CUE tracks use `ClippingAudioSource` with millisecond start and end. ReplayGain is applied as player volume, `clamp(userVolume × 10^((gain + preamp)/20), 0, 1)`, limited by the peak when clipping prevention is on |

## Results

| Capability | How it was tested | Result | Unsafe in Rust | Crates (licence) |
| --- | --- | --- | --- | --- |
| FLAC decoding | `spikes/audio`. 12 golden fixture files, plus a 60 s CD-format file encoded by `flac -8` | Both crates match every golden hash and size, and the 60 s source byte for byte. `claxon` cannot decode the 32-bit fixture; `symphonia` can. Decoding 60 s took 65 ms (`claxon`) and 45 ms (`symphonia`) | None | `claxon` 0.4.3 (Apache-2.0), `symphonia` 0.6.1 (MPL-2.0) |
| MP3 decoding | `spikes/audio`. A 60 s LAME `-V2` encode, compared with `mpg123` | Same frame count, after gapless trimming. At most 1 LSB (16-bit) apart over 5.3 million samples | None | `symphonia` |
| CUE seeking | `spikes/audio`. Accurate seeks to nine positions (CD-sector INDEX positions, packet edges, odd frames), compared with a full decode | FLAC is sample-exact at every position. MP3 differs by up to 8,863 LSB for the first 310–648 frames after a seek, because the decoder has no pre-roll. Seeking 2,304 frames (two MP3 frames) early and discarding them makes all nine sample-exact. The output start is `pts + trim_start` | None | `symphonia` |
| ReplayGain tags | `spikes/audio`. `metaflac --add-replay-gain`, then read back | `lofty` and `claxon` return exactly what `metaflac` wrote. The gain arithmetic is a pure function to port with Flutter's tests | None | `lofty` 0.26.0 (MIT OR Apache-2.0) |
| Output device | `spikes/audio`, through `cpal`; nothing is played | Finds the CoreAudio host, 7 output devices and the default device's configuration (48 kHz, 2 channels, f32) | None | `cpal` 0.17.3 (Apache-2.0) |
| Vision OCR | `spikes/vision-ocr`. Four generated samples (a cover; a rotated, blurred and noisy cover; an ISBN label; Unicode text), compared with `reference.swift`, which is Flutter's request path | The Rust output is **byte-identical** to Flutter's path, also on a JPEG with EXIF orientation 6 (rotated pixels). Latin text, the ISBN, `£` and `ö` are read exactly. The em dash becomes a hyphen. Japanese is not returned, as in Flutter | 2 blocks (`initWithURL:options:`, `boundingBox`) | `objc2-vision` 0.3.2 (Zlib OR Apache-2.0 OR MIT) |
| Keychain | `spikes/keychain`. A CLI and a packaged `.app`, both ad-hoc signed, with user interaction disabled | **Login keychain:** works across relaunches; a rebuilt binary (new ad-hoc identity) is refused with `-25293`; with interaction allowed this is expected to prompt (inferred, not tried). **Data-protection keychain:** `-34018`, missing entitlement, from both | None | `security-framework` 3.7.0 (MIT OR Apache-2.0) |
| Folder grant | `spikes/native-access`. A sandboxed, ad-hoc-signed app with `files.user-selected.read-only` and `files.bookmarks.app-scope` | **Passed (2026-12-18).** The owner picked a folder in the sandboxed app; the bookmark was saved (668 bytes). A new process, after a rebuild and re-sign of the ad-hoc app, resolved it (not stale), was granted access and listed the folder's 30 entries | 3 blocks (bookmark resolution, start and stop access) | `objc2-app-kit`, `objc2-foundation` 0.3.2 (Zlib OR Apache-2.0 OR MIT) |
| Camera | `spikes/native-access`, `./check.sh camera` | **Failed in `nokhwa` (2026-12-18).** Run by the owner with OBS's virtual camera; the prompt was approved, then `Camera::new` failed with `Could not generate required structure FourCharCode: Unknown FourCharCode 1111970369`, which is `BGRA`. `nokhwa` 0.10.11's AVFoundation backend cannot describe a BGRA-only device, so no frame was captured | None in the spike (`nokhwa` wraps it) | `nokhwa` 0.10.11 (Apache-2.0). It pulls in `block` 0.1.6, which Cargo warns a future Rust will reject |
| Audio device interruption | `spikes/audio` `play` binary: plays a FLAC file through `cpal`, and every second reports the position, the default device and stream errors | **Default-device switch (2026-12-18):** with BlackHole 2ch as the default, played at −60 dB while `ffmpeg` recorded BlackHole's input; the default was switched through CoreAudio to the Mac mini speakers for 3 s and back. BlackHole went silent for exactly that interval and the signal returned, with no stream error and no position reset: **the stream follows the default output**. This matches the `cpal` 0.17.3 source: a stream opened on the then-default device uses CoreAudio's `DefaultOutput` unit, while one opened on a named device uses `HalOutput` and reports `DeviceNotAvailable` when it disappears. The reported position runs about 6% fast while BlackHole is the device, but the audio does not: the recording's 0.25 Hz envelope repeats every 4.0 s of wall time, so only the spike's counter is off. Read from the source, not measured: for a stream on the default device `cpal` installs a no-op error callback (`device.rs:916`), so a default-device change or unplug gives the app no signal; the port needs its own CoreAudio listener if playback should pause on unplug, as a phone app pauses when headphones are removed. **Unplug:** not run; needs a person | None | `symphonia`, `cpal` |

## Decision (proposed)

The owner accepted decisions 1, 2 and 4 on 2026-12-18: `symphonia` under MPL-2.0, one platform crate allowed `unsafe`, and the sandbox. Decision 5 waits for the camera check. For decision 3 the owner deferred the signing identity and keychain choice to Phase 9 packaging; development uses the login keychain.

1. **Audio:** `symphonia` is the leading candidate for decoding and seeking, because it is the only candidate that handles every fixture, MP3 and sample-exact seeking. `claxon` is the fallback if MPL-2.0 is not acceptable; it covers 16- and 24-bit FLAC but not MP3.
   - MPL-2.0, a file-level copyleft licence, is accepted (record 0001); add `symphonia` to `deny.toml`'s MPL exceptions when it joins the workspace.
   - MP3 seeks must use about two frames of pre-roll.
   - Tags come from `lofty`.
   - The output stream comes from `cpal`. This replaces `media_kit` (libmpv) with an in-process pipeline. CUE playback can then be sample-exact instead of Flutter's millisecond clipping, which is an improvement, not a parity break: the audible content is the same to within a millisecond.
2. **OCR:** use Vision through `objc2-vision`, in a macOS-only platform crate that is the one place allowed `unsafe` (two calls), with a recorded lint exception.
3. **Keychain:** use `security-framework`, which needs no `unsafe`. Keep only secrets in the keychain (source audit §3a). Debug builds use a separate service name, because each ad-hoc rebuild loses access. Which keychain to use waits for a signing identity (see Gap list).
4. **Folder grant:** keep Flutter's model, a sandbox plus a security-scoped bookmark, unless the owner decides the app should not be sandboxed. The bookmark calls go into the same platform crate.
5. **Camera:** use `objc2-av-foundation` in the platform crate, not `nokhwa`. `nokhwa` 0.10.11 brings the `block` 0.1.6 warning and failed to open OBS's BGRA virtual camera (2026-12-18).

## Gap list

| Gap | Owner | What closes it |
| --- | --- | --- |
| Camera frame capture | User | `nokhwa` cannot open a BGRA device (OBS's virtual camera), so the spike now captures through AVFoundation (`objc2-av-foundation`, decision 5; built, not yet run). Start OBS's virtual camera, run `check.sh camera` (`SPIKE_CAMERA=n` picks another camera from the listed names), and approve the prompt |
| Audio device removal | User | Run `cargo run --release --bin play -- <file.flac> 30` in `spikes/audio` with headphones or a USB device as the default output, unplug it while it plays, and report the lines and where the sound went. Expected from the source: playback moves to the new default with no error reported. Switching the default is already measured |
| Packaged keychain access with a stable identity | User (Phase 9) | An Apple Development or Developer ID certificate, and a choice between the login and data-protection keychains. The data-protection keychain needs a team ID and the `keychain-access-groups` entitlement. Deferred by the owner to Phase 9 packaging (2026-12-18) |
| Japanese OCR | User | Optional. Flutter does not support it either |
| Native audio libraries | Agent (Phase 8B) | PRD §10 asks the backend choice to compare Rust and native-library options. Only Rust crates were measured here; AVFoundation/AudioToolbox and libmpv (Flutter's `media_kit`) were not compared |

## Consequences

- Phase 1 and later can rely on symphonia/claxon decoding being checked against the golden hashes. The audio spike becomes a regression check for whichever backend is adopted.
- The workspace keeps `unsafe_code` forbidden. The first native feature will create the platform crate and its documented exception.
- Credentials are re-entered on migration, not copied, as source audit §3a recommends.
