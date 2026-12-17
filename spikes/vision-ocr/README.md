# Vision OCR spike (P0.4)

This is throwaway code. It is a standalone Cargo package with its own `[workspace]`. It calls Apple Vision from Rust through `objc2-vision` 0.3.2 (Zlib OR Apache-2.0 OR MIT), with the same request settings as the Flutter app's `VisionOcrHelper`. `reference.swift` is that Flutter code path, made runnable as a script, and serves as the oracle.

To reproduce:

```sh
./make_samples.sh samples        # ImageMagick and macOS system fonts; the text is invented
swift reference.swift samples/*  # Flutter's path
cargo run --release -- samples/* # Rust; the output should be identical
```

The rendered samples are committed, because font rendering can change between macOS releases.
