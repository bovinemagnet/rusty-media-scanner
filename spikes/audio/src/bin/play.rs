//! Phase 0 playback and device-interruption check (P0.4). Throwaway code for a person to run:
//! it plays a FLAC file through the default output with symphonia and cpal, and every second
//! reports the position, the default output device and any stream error. Unplug headphones or
//! switch the output in Control Centre while it plays, then read what was reported.
//!
//! Usage: cargo run --release --bin play -- <file.flac> [seconds] [gain]
//! A gain of 0 is a silent smoke run: it also keeps the device's own sample rate, so the output
//! device is left exactly as it was. Otherwise cpal may switch the device to the file's rate.

use std::{fs, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}}, time::Duration};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use symphonia::core::{codecs::audio::AudioDecoderOptions, formats::{FormatOptions, TrackType, probe::Hint}, io::MediaSourceStream, meta::MetadataOptions};

fn decode(path: &str) -> (Vec<f32>, u32, usize) {
    let mss = MediaSourceStream::new(Box::new(fs::File::open(path).unwrap()), Default::default());
    let mut format = symphonia::default::get_probe().probe(&Hint::new(), mss, FormatOptions::default(), MetadataOptions::default()).unwrap();
    let track = format.default_track(TrackType::Audio).unwrap();
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(track.codec_params.as_ref().unwrap().audio().unwrap(), &AudioDecoderOptions::default()).unwrap();
    let (mut out, mut buf, mut rate, mut channels) = (Vec::new(), Vec::<f32>::new(), 0, 0);
    while let Ok(Some(packet)) = format.next_packet() {
        let audio = decoder.decode(&packet).unwrap();
        rate = audio.spec().rate();
        channels = audio.spec().channels().count();
        buf.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut buf);
        out.extend_from_slice(&buf);
    }
    (out, rate, channels)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let gain: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.5);
    let (samples, rate, channels) = decode(&args[0]);
    let host = cpal::default_host();
    let device = host.default_output_device().expect("no output device");
    let name = |d: &cpal::Device| d.description().map(|d| d.name().to_string()).unwrap_or_default();
    // Ask for the file's own rate; if the device cannot, play at its default rate and say so.
    let supported = if gain == 0.0 { None } else { device.supported_output_configs().unwrap().find(|c| c.channels() as usize == channels && c.min_sample_rate() <= rate && rate <= c.max_sample_rate() && c.sample_format() == cpal::SampleFormat::F32) };
    let config = match supported {
        Some(c) => c.with_sample_rate(rate).config(),
        None => { let c = device.default_output_config().unwrap().config(); println!("note: playing {rate} Hz audio at {} Hz", c.sample_rate); c }
    };
    let samples = Arc::new(samples);
    let position = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let (data, pos, errs) = (samples.clone(), position.clone(), errors.clone());
    let stream = device.build_output_stream(&config, move |out: &mut [f32], _| {
        let start = pos.fetch_add(out.len(), Ordering::Relaxed);
        for (i, sample) in out.iter_mut().enumerate() { *sample = data.get(start + i).copied().unwrap_or(0.0) * gain; }
    }, move |e| errs.lock().unwrap().push(format!("{e:?}")), None).expect("build stream");
    stream.play().unwrap();
    println!("playing on {:?} at {} Hz, {} channels", name(&device), config.sample_rate, config.channels);
    for second in 1..=seconds {
        std::thread::sleep(Duration::from_secs(1));
        let now = host.default_output_device().map(|d| name(&d)).unwrap_or_else(|| "none".into());
        let frames = position.load(Ordering::Relaxed) / channels;
        let new_errors: Vec<String> = errors.lock().unwrap().drain(..).collect();
        println!("{second:>3}s position {:.2}s, default output {now:?}{}", frames as f64 / config.sample_rate as f64,
            if new_errors.is_empty() { String::new() } else { format!(", stream errors {new_errors:?}") });
    }
}
