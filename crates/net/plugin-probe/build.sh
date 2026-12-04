#!/bin/sh
# Build the plugin probe as (1) a bare ad-hoc signed binary and (2) an ad-hoc signed .app
# bundle whose Info.plist carries the official bundle id, like a self-built Bambu Studio fork.
set -e
OUT=${OUT:-/tmp/bambu-net/probe}
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"
clang++ -std=c++17 -O1 -arch arm64 -Wall -Wno-unused-variable -o "$OUT/plugin-probe" "$HERE/probe.cpp"
codesign --force -s - "$OUT/plugin-probe"
APP="$OUT/PluginProbe.app"
rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS"
cp "$OUT/plugin-probe" "$APP/Contents/MacOS/BambuStudio"
BUNDLE_ID=${BUNDLE_ID:-com.bambulab.bambu-studio}
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>BambuStudio</string>
<key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
<key>CFBundleName</key><string>BambuStudio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>02.09.02.62</string>
<key>CFBundleVersion</key><string>02.09.02.62</string>
</dict></plist>
PLIST
codesign --force -s - "$APP"
echo "built $OUT/plugin-probe and $APP"
