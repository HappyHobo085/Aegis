#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

export APPIMAGE_EXTRACT_AND_RUN=1
export NO_STRIP=1

echo ">> building release AppImage (full Rust release build — takes several minutes)…"
npx tauri build --bundles appimage \
  --config src-tauri/tauri.appimage-mediaframework.conf.json

TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/src-tauri/target}"
APP=$(find "$TARGET_DIR/release/bundle/appimage" -name '*.AppImage' -printf '%T@ %p\n' 2>/dev/null \
        | sort -rn | head -1 | cut -d' ' -f2-)
[ -n "$APP" ] || { echo "ERROR: no .AppImage produced under $TARGET_DIR/release/bundle/appimage" >&2; exit 1; }

bash scripts/repack-appimage-gstreamer.sh "$APP"

echo ">> AppImage: $APP"
echo ">> size:     $(du -h "$APP" | cut -f1)"
echo ">> run it:   \"$APP\""
