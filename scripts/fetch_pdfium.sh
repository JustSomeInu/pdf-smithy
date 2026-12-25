#!/usr/bin/env bash
# Download the prebuilt pdfium shared library for a Rust target triple into
# src-tauri/resources/, where Tauri bundles it as a resource (bundle.resources).
# The release workflow does the same in CI.
#
#   scripts/fetch_pdfium.sh                       for this machine's target
#   TARGET_TRIPLE=x86_64-apple-darwin scripts/fetch_pdfium.sh
#   PDFIUM_TAG=chromium/8179 scripts/fetch_pdfium.sh   pin a release (default: latest)
set -euo pipefail
cd "$(dirname "$0")/.."

TRIPLE="${TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}"
TAG="${PDFIUM_TAG:-latest}"
OUT="src-tauri/resources"
DL="build/downloads/pdfium"
if [ "$TAG" = latest ]; then
  BASE="https://github.com/bblanchon/pdfium-binaries/releases/latest/download"
else
  BASE="https://github.com/bblanchon/pdfium-binaries/releases/download/${TAG}"
fi

case "$TRIPLE" in
  aarch64-apple-darwin)      pkg=pdfium-mac-arm64;   lib=lib/libpdfium.dylib ;;
  x86_64-apple-darwin)       pkg=pdfium-mac-x64;     lib=lib/libpdfium.dylib ;;
  x86_64-unknown-linux-gnu)  pkg=pdfium-linux-x64;   lib=lib/libpdfium.so ;;
  aarch64-unknown-linux-gnu) pkg=pdfium-linux-arm64; lib=lib/libpdfium.so ;;
  x86_64-pc-windows-msvc)    pkg=pdfium-win-x64;     lib=bin/pdfium.dll ;;
  aarch64-pc-windows-msvc)   pkg=pdfium-win-arm64;   lib=bin/pdfium.dll ;;
  *) echo "error: no pdfium build for $TRIPLE" >&2; exit 1 ;;
esac

echo "› target $TRIPLE, pdfium $TAG ($pkg)"
rm -rf "$DL"; mkdir -p "$DL" "$OUT"
curl -fL --retry 3 --retry-delay 2 --progress-bar -o "$DL/$pkg.tgz" "$BASE/$pkg.tgz"
tar -xzf "$DL/$pkg.tgz" -C "$DL"
find "$OUT" -maxdepth 1 -type f \( -name '*.dylib' -o -name '*.so' -o -name '*.dll' \) -delete
cp "$DL/$lib" "$OUT/"
[ "$(uname)" = Darwin ] && xattr -c "$OUT"/* 2>/dev/null || true
echo "› installed $OUT/$(basename "$lib")"
