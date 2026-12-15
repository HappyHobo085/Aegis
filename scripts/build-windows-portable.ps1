$ErrorActionPreference = 'Stop'

Set-Location (git rev-parse --show-toplevel)

Write-Host '>> building release Windows binary (npm run tauri -- build --no-bundle)…'
npm run tauri -- build --no-bundle
if ($LASTEXITCODE -ne 0) { throw "tauri build failed (exit $LASTEXITCODE)" }

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'src-tauri/target' }
$src = Join-Path $targetDir 'release/app.exe'
$dst = Join-Path $targetDir 'release/Aegis_x64_portable.exe'
if (-not (Test-Path $src)) { throw "expected binary not found: $src" }

Copy-Item $src -Destination $dst -Force
Write-Host ">> portable exe: $dst"
Write-Host (">> size:        {0:N1} MB" -f ((Get-Item $dst).Length / 1MB))
