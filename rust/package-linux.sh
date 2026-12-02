#!/usr/bin/env bash
# Package the native Linux build as a portable tarball.
# Run on Linux: ./package-linux.sh
set -euo pipefail

root="$(cd "$(dirname "$0")" && pwd)"
cd "$root"
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' guazzo-app/Cargo.toml | head -1)"
arch="$(uname -m)"
stage="$root/dist/Guazzo-$version-linux-$arch"

cargo build -p guazzo-app --release

rm -rf "$stage"
mkdir -p "$stage"
cp target/release/guazzo "$stage/guazzo"
cp README.md "$stage/README.md"
cp ../LICENSE "$stage/LICENSE" 2>/dev/null || true
cp ../NOTICE "$stage/NOTICE" 2>/dev/null || true

cat > "$stage/guazzo.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Guazzo
Comment=Offline image editor
Exec=guazzo
Terminal=false
Categories=Graphics;2DGraphics;RasterGraphics;
DESKTOP

tar -C "$root/dist" -czf "$root/dist/Guazzo-$version-linux-$arch.tar.gz" "Guazzo-$version-linux-$arch"
echo "Packaged $root/dist/Guazzo-$version-linux-$arch.tar.gz"
