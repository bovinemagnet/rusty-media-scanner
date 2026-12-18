//! Phase 0 native-access spike (P0.4). Throwaway code, run inside a sandboxed, ad-hoc-signed
//! `.app` by `check.sh`. Each command prints a PASS or FAIL line.
//!
//! - `folder pick`: choose a folder in the system picker, save a security-scoped bookmark.
//! - `folder restore`: in a new process, resolve the bookmark and list the folder.
//! - `camera`: ask for camera access, open the first camera through AVFoundation and grab one frame.

use std::{fs, path::PathBuf, sync::mpsc, time::Duration};

use objc2::{MainThreadMarker, runtime::Bool};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{NSData, NSFileManager, NSHomeDirectory, NSURL, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions};

/// Inside the sandbox, the home directory is the app's own container.
fn bookmark_file() -> PathBuf { PathBuf::from(NSHomeDirectory().to_string()).join("rip-library.bookmark") }

fn entries(url: &NSURL) -> Result<usize, String> {
    let path = url.path().ok_or("no path")?;
    NSFileManager::defaultManager()
        .contentsOfDirectoryAtPath_error(&path)
        .map(|items| items.count())
        .map_err(|e| e.localizedDescription().to_string())
}

fn pick(mtm: MainThreadMarker) -> Result<String, String> {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.activate();
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    if panel.runModal() != NSModalResponseOK { return Err("picker cancelled".into()); }
    let url = panel.URL().ok_or("no folder chosen")?;
    let bookmark = url
        .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(NSURLBookmarkCreationOptions::WithSecurityScope, None, None)
        .map_err(|e| e.localizedDescription().to_string())?;
    fs::write(bookmark_file(), bookmark.to_vec()).map_err(|e| e.to_string())?;
    Ok(format!("bookmark saved ({} bytes); the folder has {} entries", bookmark.len(), entries(&url)?))
}

fn restore() -> Result<String, String> {
    let bytes = fs::read(bookmark_file()).map_err(|e| format!("no saved bookmark: {e}"))?;
    let mut stale = Bool::NO;
    // SAFETY: `stale` outlives the call, and the data is a bookmark this app created.
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(&NSData::with_bytes(&bytes), NSURLBookmarkResolutionOptions::WithSecurityScope, None, &mut stale)
    }.map_err(|e| e.localizedDescription().to_string())?;
    // SAFETY: balanced by the stop call below.
    let granted = unsafe { url.startAccessingSecurityScopedResource() };
    let listed = entries(&url);
    if granted { unsafe { url.stopAccessingSecurityScopedResource() }; }
    let count = listed?;
    Ok(format!("bookmark resolved (stale: {}); access granted: {granted}; the folder has {count} entries", stale.as_bool()))
}

use objc2_av_foundation::AVCaptureVideoDataOutputSampleBufferDelegate;
use objc2_foundation::NSObjectProtocol;

objc2::define_class!(
    // Receives frames from the capture session and sends a description of the first one.
    #[unsafe(super(objc2_foundation::NSObject))]
    #[name = "RustyMediaScannerSpikeFrameDelegate"]
    struct FrameDelegate;

    unsafe impl NSObjectProtocol for FrameDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &objc2_av_foundation::AVCaptureOutput, buffer: &objc2_core_media::CMSampleBuffer, _connection: &objc2_av_foundation::AVCaptureConnection) {
            use objc2_core_video::{CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth};
            let Some(image) = (unsafe { buffer.image_buffer() }) else { return };
            let format = CVPixelBufferGetPixelFormatType(&image).to_be_bytes();
            let frame = format!("{}x{} {}", CVPixelBufferGetWidth(&image), CVPixelBufferGetHeight(&image), String::from_utf8_lossy(&format));
            if let Some(tx) = FRAMES.get() { let _ = tx.lock().unwrap().send(frame); }
        }
    }
);

static FRAMES: std::sync::OnceLock<std::sync::Mutex<mpsc::Sender<String>>> = std::sync::OnceLock::new();

fn camera() -> Result<String, String> {
    use objc2::{AllocAnyThread, msg_send, rc::Retained, runtime::ProtocolObject};
    use objc2_av_foundation::{AVCaptureDevice, AVCaptureDeviceInput, AVCaptureSession, AVCaptureVideoDataOutput, AVMediaTypeVideo};
    let video = unsafe { AVMediaTypeVideo }.ok_or("no AVMediaTypeVideo")?;
    let (tx, rx) = mpsc::channel();
    let handler = block2::RcBlock::new(move |granted: Bool| { let _ = tx.send(granted.as_bool()); });
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &handler) };
    let granted = rx.recv_timeout(Duration::from_secs(120)).map_err(|_| "no answer to the camera prompt")?;
    if !granted { return Err("camera access denied".into()); }
    #[allow(deprecated)]
    let devices = unsafe { AVCaptureDevice::devicesWithMediaType(video) };
    let names: Vec<String> = devices.iter().map(|d| unsafe { d.localizedName() }.to_string()).collect();
    let index = std::env::var("SPIKE_CAMERA").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let device = devices.iter().nth(index).ok_or(format!("no camera at index {index} in {names:?}"))?;
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }.map_err(|e| e.localizedDescription().to_string())?;
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let (frame_tx, frame_rx) = mpsc::channel();
    FRAMES.set(std::sync::Mutex::new(frame_tx)).map_err(|_| "frame channel already set")?;
    let delegate: Retained<FrameDelegate> = unsafe { msg_send![super(FrameDelegate::alloc().set_ivars(())), init] };
    let queue = dispatch2::DispatchQueue::new("spike.camera.frames", None);
    unsafe { output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue)) };
    let session = unsafe { AVCaptureSession::new() };
    unsafe { session.addInput(&input); session.addOutput(&output); session.startRunning(); }
    let frame = frame_rx.recv_timeout(Duration::from_secs(10)).map_err(|_| format!("no frame within 10 s from {:?}", names[index]));
    unsafe { session.stopRunning() };
    Ok(format!("cameras {names:?}; first frame from index {index} ({:?}): {}", names[index], frame?))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mtm = MainThreadMarker::new().expect("main thread");
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["folder", "pick"] => pick(mtm),
        ["folder", "restore"] => restore(),
        ["camera"] => camera(),
        _ => Err("usage: folder pick | folder restore | camera".into()),
    };
    match result {
        Ok(message) => println!("PASS {}: {message}", args.join(" ")),
        Err(message) => println!("FAIL {}: {message}", args.join(" ")),
    }
}
