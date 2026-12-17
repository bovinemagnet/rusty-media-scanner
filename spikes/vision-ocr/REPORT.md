# Vision OCR spike: report (2026-12-18)

Apple M4 Pro, macOS 27.2.1. `swift reference.swift samples/*` runs the Flutter app's request path. `cargo run --release -- samples/*` runs the Rust one. The two outputs are byte-identical:

```json
{"image":"cover-rotated-noisy.jpg","blocks":[{"text":"THE QUIET","confidence":1.000,"area":0.0653},{"text":"HARBOUR","confidence":1.000,"area":0.0582},{"text":"Ada Penrose","confidence":1.000,"area":0.0229},{"text":"A Novel","confidence":1.000,"area":0.0053}]}
{"image":"cover.png","blocks":[{"text":"THE QUIET","confidence":1.000,"area":0.0437},{"text":"HARBOUR","confidence":1.000,"area":0.0414},{"text":"Ada Penrose","confidence":1.000,"area":0.0151},{"text":"A Novel","confidence":1.000,"area":0.0031}]}
{"image":"label.png","blocks":[{"text":"ISBN 978-0-14-103614-4","confidence":1.000,"area":0.0974},{"text":"Price £8.99","confidence":1.000,"area":0.0281}]}
{"image":"unicode.png","blocks":[{"text":"Björk - Homogenic","confidence":1.000,"area":0.1281}]}
```

Observations:

- Latin text is read exactly, including the ISBN, `£` and `ö`, even on the rotated, blurred and noisy cover.
- The em dash comes back as a hyphen.
- The Japanese line is not returned. Like Flutter, the request sets no `recognitionLanguages`, so this matches Flutter's behaviour. Supporting Japanese would be a product decision, not a port requirement.
- **Unsafe code:** the Rust side needs two `unsafe` blocks, `VNImageRequestHandler::initWithURL_options` and `boundingBox`. Everything else in `objc2-vision` 0.3.2 used here is a safe binding. The workspace forbids `unsafe_code`, so production OCR needs one of two things: a small platform crate with a recorded exception, or safe wrappers upstream.
- **EXIF orientation:** on a JPEG whose pixels are rotated 90° with EXIF orientation 6 (made from `label.png` with ImageMagick and `exiftool -Orientation#=6`, not committed), both paths read the ISBN and price and agree byte for byte.
- **Image loading:** the Rust path loads the image through ImageIO by URL, while Flutter goes through `NSImage`. The results are identical on these samples.
