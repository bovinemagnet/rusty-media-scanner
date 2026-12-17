#!/bin/sh
# Runs the keychain cases from decision record 0003. Uses its own service name; cleans up after.
set -u
work=${1:?usage: run.sh WORK_DIR}
mkdir -p "$work"
build() { SPIKE_BUILD=$1 cargo build --release -q && cp target/release/spike-keychain "$work/$1"; }
build a && build b
echo "## 1. Login (file-based) keychain, ad-hoc-signed CLI"
"$work/a" write legacy secret-1
"$work/a" read legacy
echo "(new process, same binary)"; "$work/a" read legacy
echo "(rebuilt binary, so a different ad-hoc signature)"; "$work/b" read legacy
"$work/a" delete legacy
echo "## 2. Data-protection keychain (flutter_secure_storage's default), ad-hoc-signed CLI"
"$work/a" write protected secret-2
echo "## 3. Packaged .app, ad-hoc signed, provisional bundle ID"
app="$work/Spike.app"; rm -rf "$app"; mkdir -p "$app/Contents/MacOS"
cp "$work/a" "$app/Contents/MacOS/spike-keychain"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.paulsnow.rustymediascanner</string>
<key>CFBundleExecutable</key><string>spike-keychain</string>
<key>CFBundleName</key><string>Spike</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
codesign --force -s - --identifier com.paulsnow.rustymediascanner "$app" 2>&1
codesign -dv "$app" 2>&1 | grep -E '^(Identifier|Signature|TeamIdentifier)'
"$app/Contents/MacOS/spike-keychain" write protected secret-3
"$app/Contents/MacOS/spike-keychain" write legacy secret-4
"$app/Contents/MacOS/spike-keychain" read legacy
"$app/Contents/MacOS/spike-keychain" delete legacy
echo "## Clean-up check"
security find-generic-password -s com.paulsnow.rustymediascanner.spike >/dev/null 2>&1 && echo "item left behind" || echo "no spike item left in the login keychain"
