#!/usr/bin/env bash
set -euo pipefail

APP="${1:-}"
[ -n "$APP" ] || { echo "usage: $0 <path/to/AppImage>" >&2; exit 2; }
[ -f "$APP" ] || { echo "ERROR: no such file: $APP" >&2; exit 1; }

CACHE="${AEGIS_APPIMAGETOOL_CACHE:-$HOME/.cache/aegis-tools}"
TOOL="$CACHE/appimagetool-1.9.1-x86_64.AppImage"
TOOL_URL="https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage"
TOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
RUNTIME="$CACHE/type2-runtime-20251108-x86_64"
RUNTIME_URL="https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
RUNTIME_SHA256="2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"

PLUGIN_SRC=""
for d in /usr/lib64/gstreamer-1.0 /usr/lib/x86_64-linux-gnu/gstreamer-1.0 /usr/lib/gstreamer-1.0; do
  [ -d "$d" ] || continue
  probe=$(ls "$d"/libgstcoreelements.so 2>/dev/null | head -1)
  [ -n "$probe" ] || continue
  if file -b "$probe" | grep -q 'ELF 64-bit'; then PLUGIN_SRC="$d"; break; fi
done
SCANNER_SRC=""
for s in /usr/libexec/gstreamer-1.0/gst-plugin-scanner /usr/lib/gstreamer-1.0/gst-plugin-scanner; do
  [ -f "$s" ] && file -b "$s" | grep -q 'ELF 64-bit' && { SCANNER_SRC="$s"; break; }
done
if [ -z "$PLUGIN_SRC" ] || [ -z "$SCANNER_SRC" ]; then
  echo "!! no 64-bit GStreamer plugins + scanner on this host — leaving the AppImage as-is." >&2
  echo "!! HTML5 media and the first-open stall will both persist." >&2
  exit 3
fi
echo ">> host plugins:  $PLUGIN_SRC"
echo ">> host scanner:  $SCANNER_SRC"

fetch_verified() { # <dest> <url> <sha256>
  if [ ! -f "$1" ]; then
    echo ">> fetching $(basename "$1") into $CACHE…"
    mkdir -p "$CACHE"
    curl -fsSL -o "$1.part" "$2"
    mv "$1.part" "$1"
  fi
  if ! printf '%s  %s\n' "$3" "$1" | sha256sum -c --quiet -; then
    echo "ERROR: checksum mismatch for $1 — refusing to run it. Delete it to re-fetch;" >&2
    echo "       if it mismatches again, the upstream asset changed: verify, then bump the pin." >&2
    exit 1
  fi
}
fetch_verified "$TOOL" "$TOOL_URL" "$TOOL_SHA256"
fetch_verified "$RUNTIME" "$RUNTIME_URL" "$RUNTIME_SHA256"
chmod +x "$TOOL"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
OUT="$WORK/$(basename "$APP")"
echo ">> extracting…"
( cd "$WORK" && APPIMAGE_EXTRACT_AND_RUN=1 "$APP" --appimage-extract >/dev/null 2>&1 )
ROOT="$WORK/squashfs-root"
[ -d "$ROOT" ] || { echo "ERROR: extraction produced no squashfs-root" >&2; exit 1; }

echo ">> replacing the plugin set…"
rm -rf "$ROOT/usr/lib/gstreamer-1.0"
mkdir -p "$ROOT/usr/lib/gstreamer-1.0"
cp -a "$PLUGIN_SRC"/libgst*.so "$ROOT/usr/lib/gstreamer-1.0/"
mkdir -p "$ROOT/usr/libexec/gstreamer-1.0"
cp -a "$SCANNER_SRC" "$ROOT/usr/libexec/gstreamer-1.0/gst-plugin-scanner"
rm -rf "$ROOT/usr/lib/gstreamer1.0"

echo ">> rewriting the gstreamer hook…"
cat > "$ROOT/apprun-hooks/linuxdeploy-plugin-gstreamer.sh" <<'HOOK'
#! /bin/bash
export GST_PLUGIN_SYSTEM_PATH_1_0="${APPDIR}/usr/lib/gstreamer-1.0"
export GST_PLUGIN_PATH_1_0="${APPDIR}/usr/lib/gstreamer-1.0"
export GST_PLUGIN_SCANNER_1_0="${APPDIR}/usr/libexec/gstreamer-1.0/gst-plugin-scanner"
HOOK

echo ">> repacking…"
( cd "$WORK" && ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --runtime-file "$RUNTIME" squashfs-root "$OUT" >/dev/null 2>&1 )
[ -f "$OUT" ] || { echo "ERROR: repack produced nothing" >&2; exit 1; }

got=$(file -b "$ROOT/usr/lib/gstreamer-1.0/libgstcoreelements.so" | grep -oE 'ELF [0-9]+-bit')
[ "$got" = "ELF 64-bit" ] || { echo "ERROR: bundled plugin is $got, expected 64-bit" >&2; exit 1; }

cat "$OUT" > "$APP"          # write in place: keeps the path/inode stable for callers
echo ">> repacked: $APP"
echo ">> plugins:   $(ls "$ROOT/usr/lib/gstreamer-1.0"/libgst*.so | wc -l) (64-bit)"
echo ">> size:      $(du -h "$APP" | cut -f1)"