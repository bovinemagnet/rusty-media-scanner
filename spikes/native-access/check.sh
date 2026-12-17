#!/bin/sh
# Builds the spike into a sandboxed, ad-hoc-signed app and runs one check through Launch Services,
# so macOS attributes the picker and the camera prompt to the app, not to the terminal.
#   ./check.sh folder   # pick a folder, then restore its bookmark in a new process
#   ./check.sh camera   # approve the camera prompt; SPIKE_CAMERA=n picks another camera
# Each result line is also appended to target/results.txt.
set -eu
cd "$(dirname "$0")"
cargo build --release -q
app=target/RustyMediaScannerSpike.app
rm -rf "$app"; mkdir -p "$app/Contents/MacOS"
cp target/release/spike-native-access "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.paulsnow.rustymediascanner.spike</string>
<key>CFBundleExecutable</key><string>spike-native-access</string>
<key>CFBundleName</key><string>Rusty Media Scanner spike</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSCameraUsageDescription</key><string>Phase 0 spike: grab one camera frame to prove capture works.</string>
</dict></plist>
PLIST
cat > target/entitlements.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>com.apple.security.app-sandbox</key><true/>
<key>com.apple.security.files.user-selected.read-only</key><true/>
<key>com.apple.security.files.bookmarks.app-scope</key><true/>
<key>com.apple.security.device.camera</key><true/>
</dict></plist>
PLIST
codesign --force -s - --entitlements target/entitlements.plist "$app" 2>/dev/null
run() { out=$(mktemp); open -W -n --stdout "$out" --stderr "$out" --env "SPIKE_CAMERA=${SPIKE_CAMERA:-0}" "$app" --args "$@"; cat "$out" | tee -a target/results.txt; rm -f "$out"; }
case "${1:-}" in
  folder) run folder pick; run folder restore ;;
  camera) run camera ;;
  probe) run folder restore ;;
  *) echo "usage: $0 folder|camera"; exit 2 ;;
esac
