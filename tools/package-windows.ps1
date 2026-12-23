# Builds the release exes and zips them to dist\Infinite-windows-<arch>.zip. Run from the repo root.
$ErrorActionPreference = 'Stop'
cargo build --release -p infinite -p infinite-cli
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$out = "dist\Infinite-windows-$arch"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\release\infinite.exe "$out\Infinite.exe"
Copy-Item target\release\infinite-cli.exe "$out\infinite-cli.exe"
Compress-Archive -Force "$out\*" "$out.zip"
Get-Item "$out\Infinite.exe", "$out.zip" | Format-Table Name, Length
