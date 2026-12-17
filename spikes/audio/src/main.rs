//! Phase 0 audio backend spike (P0.4). Throwaway code: it measures candidate crates against the
//! audio golden fixtures and reference tools, and prints a report. Nothing here is product code.
//!
//! Usage: cargo run --release -- <repository root> <scratch directory>

use std::{fs, path::{Path, PathBuf}, process::Command};

use sha2::{Digest, Sha256};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error,
    formats::{FormatOptions, SeekMode, SeekTo, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
    units::Timestamp,
};

/// Interleaved samples, at full 32-bit scale for symphonia and at the file's own depth for claxon.
struct Pcm { samples: Vec<i32>, channels: usize, rate: u32 }

/// The app's rule: always 16-bit, by an arithmetic shift with no dithering.
fn to_16_bit_le(samples: &[i32], shift: i32) -> Vec<u8> {
    samples.iter().flat_map(|&s| {
        let v = if shift >= 0 { s >> shift } else { s << -shift };
        (v as i16).to_le_bytes()
    }).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn claxon_decode(path: &Path) -> Result<(Pcm, u32), String> {
    let mut reader = claxon::FlacReader::open(path).map_err(|e| e.to_string())?;
    let info = reader.streaminfo();
    let samples = reader.samples().collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    Ok((Pcm { samples, channels: info.channels as usize, rate: info.sample_rate }, info.bits_per_sample))
}

fn open(path: &Path, ext: &str) -> Result<(Box<dyn symphonia::core::formats::FormatReader>, Box<dyn symphonia::core::codecs::audio::AudioDecoder>, u32), String> {
    let src = fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let track = format.default_track(TrackType::Audio).ok_or("no audio track")?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no audio parameters")?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let id = track.id;
    Ok((format, decoder, id))
}

/// Decodes from the current position. Returns the samples and the timestamp of the first packet.
fn drain(format: &mut dyn symphonia::core::formats::FormatReader, decoder: &mut dyn symphonia::core::codecs::audio::AudioDecoder, track: u32, max_frames: Option<usize>) -> Result<(Pcm, Option<i64>), String> {
    let mut out = Vec::new();
    let (mut channels, mut rate, mut first) = (0, 0, None);
    let mut buf = Vec::<i32>::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != track { continue; }
        // The decoder drops `trim_start` delay frames, so its output begins after them.
        first.get_or_insert(packet.pts.get() + packet.trim_start.get() as i64);
        match decoder.decode(&packet) {
            Ok(audio) => {
                channels = audio.spec().channels().count();
                rate = audio.spec().rate();
                buf.resize(audio.samples_interleaved(), 0);
                audio.copy_to_slice_interleaved(&mut buf);
                out.extend_from_slice(&buf);
            }
            Err(Error::DecodeError(e)) => return Err(format!("decode error: {e}")),
            Err(e) => return Err(e.to_string()),
        }
        if max_frames.is_some_and(|max| channels > 0 && out.len() / channels >= max) { break; }
    }
    Ok((Pcm { samples: out, channels, rate }, first))
}

fn symphonia_decode(path: &Path, ext: &str) -> Result<Pcm, String> {
    let (mut format, mut decoder, track) = open(path, ext)?;
    drain(format.as_mut(), decoder.as_mut(), track, None).map(|(pcm, _)| pcm)
}

fn flac_parity(root: &Path) {
    println!("## FLAC decoding against the audio golden fixtures (16-bit output by the app's shift rule)\n");
    println!("| File | Expected | claxon | symphonia |\n| --- | --- | --- | --- |");
    let cases: serde_json::Value = serde_json::from_str(&fs::read_to_string(root.join("tests/fixtures/flutter-golden/audio/cases.json")).unwrap()).unwrap();
    for (name, case) in cases["flac"].as_object().unwrap() {
        let Some(case) = case.as_object() else { continue };
        let path = root.join("tests/fixtures/flutter-golden/audio/inputs/flac").join(name);
        let (want, key) = match (case.get("decoded_sha256"), case.get("decoded_bytes"), case.get("error")) {
            (Some(hash), _, _) => (hash.as_str().unwrap().to_string(), "sha"),
            (None, Some(bytes), _) => (bytes.to_string(), "bytes"),
            _ => ("error".to_string(), "error"),
        };
        let grade = |bytes: Result<Vec<u8>, String>| match bytes {
            Ok(bytes) => {
                let got = if key == "sha" { sha256_hex(&bytes) } else { bytes.len().to_string() };
                if got == want { "match".to_string() } else if key == "error" { format!("decoded {} bytes; the app errors", bytes.len()) } else { format!("**differs** ({})", &got[..got.len().min(16)]) }
            }
            Err(e) if key == "error" => format!("error, as the app (`{e}`)"),
            Err(e) => format!("**error** `{e}`"),
        };
        let claxon = grade(claxon_decode(&path).map(|(pcm, bits)| to_16_bit_le(&pcm.samples, bits as i32 - 16)));
        let symphonia = grade(symphonia_decode(&path, "flac").map(|pcm| to_16_bit_le(&pcm.samples, 16)));
        let shown = if key == "sha" { format!("sha256 {}…", &want[..12]) } else if key == "bytes" { format!("{want} bytes") } else { want };
        println!("| `{name}` | {shown} | {claxon} | {symphonia} |");
    }
    println!();
}

/// CUE tracks start on CD sector boundaries (588 frames). Seek there and compare with a full decode.
fn seek_accuracy(path: &Path, ext: &str, targets: &[i64], preroll: i64) {
    println!("## Sample-accurate seeking with symphonia (`{}`, pre-roll {preroll} frames)\n", path.file_name().unwrap().to_string_lossy());
    println!("| Target frame | First packet pts | Frames compared | Result |\n| --- | --- | --- | --- |");
    let full = symphonia_decode(path, ext).unwrap();
    let ch = full.channels;
    for &target in targets {
        let (mut format, mut decoder, track) = open(path, ext).unwrap();
        let seek = format.seek(SeekMode::Accurate, SeekTo::Timestamp { ts: Timestamp::new((target - preroll).max(0)), track_id: track });
        if let Err(e) = seek { println!("| {target} | – | 0 | **seek failed** `{e}` |"); continue; }
        decoder.reset();
        let (pcm, first) = drain(format.as_mut(), decoder.as_mut(), track, Some(8192 + preroll as usize)).unwrap();
        let first = first.unwrap();
        let skip = (target - first) as usize;
        let got = &pcm.samples[skip * ch..];
        let n = (got.len() / ch).min(4096).min(full.samples.len() / ch - target as usize);
        let want = &full.samples[target as usize * ch..(target as usize + n) * ch];
        let ok = got[..n * ch] == *want;
        // Where they differ, measure how far (16-bit units) and from which frame the output converges.
        let diff = |i: usize| ((got[i] >> 16) - (want[i] >> 16)).abs();
        let max = (0..n * ch).map(diff).max().unwrap_or(0);
        let settled = (0..n).rev().find(|&f| (0..ch).any(|c| diff(f * ch + c) > 1)).map_or(0, |f| f + 1);
        let result = if ok { "sample-exact".to_string() } else { format!("**differs**: max {max}; within ±1 from frame {settled}") };
        println!("| {target} | {first} | {n} | {result} |");
    }
    println!();
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("tool missing");
    assert!(out.status.success(), "{:?}: {}", cmd, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn mp3(scratch: &Path) {
    println!("## MP3 decoding: symphonia against mpg123 (reference) on a 60 s LAME -V2 encode\n");
    let mp3 = scratch.join("long.mp3");
    let raw = scratch.join("mp3-mpg123.raw");
    run(Command::new("mpg123").args(["-q", "-e", "s16", "-O"]).arg(&raw).arg(&mp3));
    let reference: Vec<i16> = fs::read(&raw).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    match symphonia_decode(&mp3, "mp3") {
        Err(e) => println!("symphonia failed: `{e}`\n"),
        Ok(pcm) => {
            let ours: Vec<i16> = pcm.samples.iter().map(|&s| (s >> 16) as i16).collect();
            // Find the alignment (decoders differ in how much encoder delay they trim).
            let best = (-3000i64..=3000).map(|lag| {
                let pairs = (0..ours.len()).filter_map(|i| {
                    let j = i as i64 + lag;
                    (j >= 0 && (j as usize) < reference.len()).then(|| (ours[i] as i32 - reference[j as usize] as i32).abs())
                });
                let (mut max, mut count) = (0, 0usize);
                for d in pairs { max = max.max(d); count += 1; }
                (max, lag, count)
            }).filter(|&(_, _, count)| count > ours.len() / 2).min().unwrap();
            println!("- Frames: symphonia {}, mpg123 {} ({} Hz, {} channels).", ours.len() / pcm.channels, reference.len() / 2, pcm.rate, pcm.channels);
            println!("- Best alignment: symphonia sample i = mpg123 sample i{:+}; maximum absolute difference {} (16-bit units) over {} samples.\n", best.1, best.0, best.2);
        }
    }
}

fn replay_gain(scratch: &Path) {
    println!("## ReplayGain tags: lofty and claxon against metaflac (60 s source)\n");
    let copy = scratch.join("replaygain.flac");
    fs::copy(scratch.join("long.flac"), &copy).unwrap();
    run(Command::new("metaflac").arg("--add-replay-gain").arg(&copy));
    let names = ["REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_ALBUM_PEAK"];
    let reader = claxon::FlacReader::open(&copy).unwrap();
    use lofty::{file::TaggedFileExt, tag::{ItemKey, Accessor as _}};
    let tagged = lofty::read_from_path(&copy).unwrap();
    let tag = tagged.primary_tag().unwrap();
    let _ = tag.title();
    let keys = [ItemKey::ReplayGainTrackGain, ItemKey::ReplayGainTrackPeak, ItemKey::ReplayGainAlbumGain, ItemKey::ReplayGainAlbumPeak];
    println!("| Tag | metaflac | claxon | lofty |\n| --- | --- | --- | --- |");
    for (name, key) in names.iter().zip(keys) {
        let want = run(Command::new("metaflac").arg(format!("--show-tag={name}")).arg(&copy)).trim().split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default();
        let claxon = reader.get_tag(name).next().unwrap_or("–").to_string();
        let lofty = tag.get_string(key).unwrap_or("–").to_string();
        let mark = |v: &str| if v == want { format!("`{v}` (same)") } else { format!("**`{v}`**") };
        println!("| `{name}` | `{want}` | {} | {} |", mark(&claxon), mark(&lofty));
    }
    println!();
}

fn output_device() {
    use cpal::traits::{DeviceTrait, HostTrait};
    println!("## Output device (cpal; nothing is played)\n");
    let host = cpal::default_host();
    match host.default_output_device() {
        None => println!("- No default output device.\n"),
        Some(device) => {
            let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|e| format!("unknown ({e})"));
            let config = device.default_output_config().map(|c| format!("{} Hz, {} channels, {:?}", c.sample_rate(), c.channels(), c.sample_format())).unwrap_or_else(|e| e.to_string());
            let count = host.output_devices().map(|d| d.count()).unwrap_or(0);
            println!("- Host `{:?}`; {count} output devices; default output has the config {config} (name withheld: `{}` characters).\n", host.id(), name.chars().count());
        }
    }
}

/// Both crates against the WAV that `flac` encoded, with decode times (release build).
fn long_decode(scratch: &Path) {
    println!("## 60 s CD-format FLAC (flac -8): decoded PCM against the source WAV\n");
    let wav = fs::read(scratch.join("long.wav")).unwrap();
    let want = sha256_hex(&wav[44..]);
    let path = scratch.join("long.flac");
    let start = std::time::Instant::now();
    let claxon = claxon_decode(&path).map(|(pcm, bits)| sha256_hex(&to_16_bit_le(&pcm.samples, bits as i32 - 16)));
    let claxon_ms = start.elapsed().as_millis();
    let start = std::time::Instant::now();
    let symphonia = symphonia_decode(&path, "flac").map(|pcm| sha256_hex(&to_16_bit_le(&pcm.samples, 16)));
    let symphonia_ms = start.elapsed().as_millis();
    let grade = |r: Result<String, String>| match r { Ok(h) if h == want => "identical".to_string(), Ok(_) => "**differs**".into(), Err(e) => format!("**error** `{e}`") };
    println!("- claxon: {} ({claxon_ms} ms); symphonia: {} ({symphonia_ms} ms).\n", grade(claxon), grade(symphonia));
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let (root, scratch) = (&args[0], &args[1]);
    fs::create_dir_all(scratch).unwrap();
    flac_parity(root);
    long_decode(scratch);
    // CUE INDEX positions are whole CD sectors (588 frames); also try packet edges and odd frames.
    let cue = |m: i64, s: i64, f: i64| (m * 60 * 75 + s * 75 + f) * 588;
    let targets = [0, 588, cue(0, 3, 12), 4096, 4097, cue(0, 17, 74), cue(0, 30, 0), 12_345 * 100 + 7, cue(0, 59, 70)];
    seek_accuracy(&scratch.join("long.flac"), "flac", &targets, 0);
    seek_accuracy(&scratch.join("long.mp3"), "mp3", &targets, 0);
    // Two MP3 frames (2 × 1152) of pre-roll refill the decoder's overlap and bit reservoir.
    seek_accuracy(&scratch.join("long.mp3"), "mp3", &targets, 2304);
    mp3(scratch);
    replay_gain(scratch);
    output_device();
}
