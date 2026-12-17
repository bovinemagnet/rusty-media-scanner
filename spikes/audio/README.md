# Audio backend spike (P0.4)

This is throwaway code. It is a standalone Cargo package with its own `[workspace]`, so it never joins the app's dependency graph or `deny.toml`. It measures:

- `claxon` 0.4.3 (Apache-2.0) and `symphonia` 0.6.1 (MPL-2.0) against the audio golden fixtures;
- sample-accurate seeking at CUE positions;
- MP3 decoding against `mpg123`;
- ReplayGain tag reading with `lofty` 0.26.0 (MIT OR Apache-2.0);
- output-device discovery with `cpal` 0.17.3 (Apache-2.0).

To reproduce, with `flac`, `metaflac`, `lame` and `mpg123` on `PATH`:

```sh
S=$(mktemp -d)
python3 make_source.py "$S/long.wav"
flac -8 -f -s -o "$S/long.flac" "$S/long.wav"
lame --quiet -V2 "$S/long.wav" "$S/long.mp3"
cargo run --release -- ../.. "$S"
```

`REPORT.md` holds the output from the run recorded in decision record 0003.

## Playback and device interruption (for a person to run)

`src/bin/play.rs` plays a FLAC file through the default output, using `symphonia` and `cpal`. Every second it reports the position, the current default output device and any stream error. While it plays, unplug headphones or switch the output in Control Centre, then read what it reported. It plays audibly (at half volume), so only the silent smoke run was done for the record.

```sh
cargo run --release --bin play -- "$S/long.flac" 30
```

A third argument sets the gain. `0` is a silent smoke run at the device's own sample rate; it ran for 3 s here and reported position each second. At other gains, cpal may switch the output device to the file's sample rate for the duration.
