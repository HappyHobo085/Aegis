#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 || {
  echo "ERROR: mingw-w64 gcc not found (Fedora: sudo dnf install mingw64-gcc)" >&2
  exit 1
}
rustup target list --installed 2>/dev/null | grep -qx x86_64-pc-windows-gnu || {
  echo "ERROR: rust target missing — run: rustup target add x86_64-pc-windows-gnu" >&2
  exit 1
}

echo ">> building renderer (dist) for embedding…"
npm run build:renderer

echo ">> cross-compiling release exe (cargo, x86_64-pc-windows-gnu / GNU)…"
cargo build --locked --release --features tauri/custom-protocol --target x86_64-pc-windows-gnu --manifest-path src-tauri/Cargo.toml

SRC=src-tauri/target/x86_64-pc-windows-gnu/release/app.exe
DST=src-tauri/target/x86_64-pc-windows-gnu/release/Aegis_x64_portable.exe
[ -f "$SRC" ] || {
  echo "ERROR: $SRC not produced — the GNU cross-link likely failed." >&2
  echo "       Use scripts/build-windows-portable.ps1 on Windows (MSVC) for the shipped exe." >&2
  exit 1
}
cp -f "$SRC" "$DST"
echo ">> portable exe (GNU cross): $DST"
echo ">> size: $(du -h "$DST" | cut -f1)"
echo ">> NOTE: GNU cross-build — validate on real Windows; the shipped exe is MSVC (CI/.ps1)."
