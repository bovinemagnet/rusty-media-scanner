//! Phase 0 Vision OCR spike (P0.4). Throwaway code: it runs the same Vision request as the
//! Flutter app's `VisionOcrHelper.recogniseTextStructured` from Rust, and prints one JSON line per
//! image: the observations ordered by bounding-box area, largest first.
//!
//! Usage: cargo run --release -- <image>...

use objc2::{AnyThread as _, rc::Retained};
use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

struct Block { text: String, confidence: f32, area: f64 }

fn recognise(path: &str) -> Result<Vec<Block>, String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    // Same settings as the Flutter app: accurate recognition with language correction.
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    // SAFETY: an empty options dictionary has the type Vision expects.
    let handler = unsafe { VNImageRequestHandler::initWithURL_options(VNImageRequestHandler::alloc(), &url, &NSDictionary::new()) };
    let as_request: &VNRequest = &request;
    handler.performRequests_error(&NSArray::from_slice(&[as_request])).map_err(|e| e.localizedDescription().to_string())?;
    let mut blocks: Vec<Block> = request.results().map(|r| r.to_vec()).unwrap_or_default().iter().filter_map(|observation| {
        let candidate: Retained<_> = observation.topCandidates(1).firstObject()?;
        // SAFETY: `boundingBox` is a plain struct getter on a live observation.
        let bounds = unsafe { observation.boundingBox() };
        Some(Block { text: candidate.string().to_string(), confidence: candidate.confidence(), area: bounds.size.width * bounds.size.height })
    }).collect();
    blocks.sort_by(|a, b| b.area.total_cmp(&a.area));
    Ok(blocks)
}

fn main() {
    for path in std::env::args().skip(1) {
        match recognise(&path) {
            Ok(blocks) => {
                let items: Vec<String> = blocks.iter().map(|b| format!("{{\"text\":{:?},\"confidence\":{:.3},\"area\":{:.4}}}", b.text, b.confidence, b.area)).collect();
                println!("{{\"image\":{:?},\"blocks\":[{}]}}", path.rsplit('/').next().unwrap(), items.join(","));
            }
            Err(e) => println!("{{\"image\":{:?},\"error\":{e:?}}}", path),
        }
    }
}
