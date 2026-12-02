#!/usr/bin/env bash
# Package the native macOS build as a minimal .app bundle.
# Run on macOS: ./package-macos.sh
set -euo pipefail

root="$(cd "$(dirname "$0")" && pwd)"
cd "$root"
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' guazzo-app/Cargo.toml | head -1)"
arch="$(uname -m)"
stage="$root/dist/Guazzo-$version-macos-$arch"
app="$stage/Guazzo.app"

cargo build -p guazzo-app --release

rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/guazzo "$app/Contents/MacOS/guazzo"
chmod +x "$app/Contents/MacOS/guazzo"
cp README.md "$stage/README.md"
cp ../LICENSE "$stage/LICENSE" 2>/dev/null || true
cp ../NOTICE "$stage/NOTICE" 2>/dev/null || true

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Guazzo</string>
  <key>CFBundleDisplayName</key><string>Guazzo</string>
  <key>CFBundleIdentifier</key><string>io.guazzo.app</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleExecutable</key><string>guazzo</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

tar -C "$root/dist" -czf "$root/dist/Guazzo-$version-macos-$arch.tar.gz" "Guazzo-$version-macos-$arch"
echo "Packaged $root/dist/Guazzo-$version-macos-$arch.tar.gz"
