// The Flutter app's VisionOcrHelper.recogniseTextStructured (MyMediaScanner
// macos/Runner/MainFlutterWindow.swift at 456c25d), run synchronously as a script so its output
// can be compared with the Rust spike. Same request settings and the same NSImage loading path.
import AppKit
import Vision

for path in CommandLine.arguments.dropFirst() {
  let name = (path as NSString).lastPathComponent
  guard let cgImage = NSImage(contentsOf: URL(fileURLWithPath: path))?.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    print("{\"image\":\"\(name)\",\"error\":\"load failed\"}"); continue
  }
  let request = VNRecognizeTextRequest()
  request.recognitionLevel = .accurate
  request.usesLanguageCorrection = true
  try VNImageRequestHandler(cgImage: cgImage, options: [:]).perform([request])
  let blocks = (request.results ?? []).compactMap { observation -> (String, Float, Double)? in
    guard let candidate = observation.topCandidates(1).first else { return nil }
    return (candidate.string, candidate.confidence, Double(observation.boundingBox.width * observation.boundingBox.height))
  }.sorted { $0.2 > $1.2 }
  let items = blocks.map { b -> String in
    let text = String(data: try! JSONEncoder().encode(b.0), encoding: .utf8)!
    return "{\"text\":\(text),\"confidence\":\(String(format: "%.3f", b.1)),\"area\":\(String(format: "%.4f", b.2))}"
  }
  print("{\"image\":\"\(name)\",\"blocks\":[\(items.joined(separator: ","))]}")
}
