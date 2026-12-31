# Build the Rust O1C Studio release executable and place it in dist\O1C-Studio.exe.
# Usage (from anywhere):  .\build_exe.ps1
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

Write-Host "== O1C Studio - Rust release build ==" -ForegroundColor Cyan

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found. Install Rust stable (rustup) and reopen the terminal."
}

$manifest = Join-Path $PSScriptRoot "Cargo.toml"
& cargo build --release --bin O1C-Studio --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

$src = Join-Path $PSScriptRoot "target\release\O1C-Studio.exe"
if (-not (Test-Path -LiteralPath $src)) { throw "release artifact not found: $src" }

$dist = Join-Path $PSScriptRoot "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$dst = Join-Path $dist "O1C-Studio.exe"
Copy-Item -LiteralPath $src -Destination $dst -Force

$size = (Get-Item -LiteralPath $dst).Length / 1MB
Write-Host ""
Write-Host ("OK: {0}" -f $dst) -ForegroundColor Green
Write-Host ("Size: {0:N1} MB" -f $size)
Write-Host "Double-click dist\O1C-Studio.exe to run. Python/PySide6 are not required."