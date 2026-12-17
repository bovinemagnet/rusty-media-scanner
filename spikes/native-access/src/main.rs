//! Phase 0 native-access spike (P0.4). Throwaway code, run inside a sandboxed, ad-hoc-signed
//! `.app` by `check.sh`. Each command prints a PASS or FAIL line.
//!
//! - `folder pick`: choose a folder in the system picker, save a security-scoped bookmark.
//! - `folder restore`: in a new process, resolve the bookmark and list the folder.
//! - `camera`: ask for camera access, open the first camera and grab one frame.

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

fn camera() -> Result<String, String> {
    use nokhwa::{Camera, pixel_format::RgbFormat, utils::{ApiBackend, CameraIndex, RequestedFormat, RequestedFormatType}};
    let (tx, rx) = mpsc::channel();
    nokhwa::nokhwa_initialize(move |granted| { let _ = tx.send(granted); });
    let granted = rx.recv_timeout(Duration::from_secs(120)).map_err(|_| "no answer to the camera prompt")?;
    if !granted { return Err("camera access denied".into()); }
    let cameras = nokhwa::query(ApiBackend::Auto).map_err(|e| e.to_string())?;
    let names: Vec<String> = cameras.iter().map(|c| c.human_name()).collect();
    let index = std::env::var("SPIKE_CAMERA").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut camera = Camera::new(CameraIndex::Index(index), RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestResolution)).map_err(|e| e.to_string())?;
    camera.open_stream().map_err(|e| e.to_string())?;
    let frame = camera.frame().map_err(|e| e.to_string())?;
    let _ = camera.stop_stream();
    let bytes = frame.buffer();
    let distinct = bytes.iter().step_by(97).collect::<std::collections::BTreeSet<_>>().len();
    Ok(format!("cameras {names:?}; frame from index {index}: {} at {:?} format, {} bytes, {distinct} distinct sampled byte values", frame.resolution(), frame.source_frame_format(), bytes.len()))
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
