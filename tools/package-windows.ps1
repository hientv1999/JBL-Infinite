# Builds the release exe, zips it and makes the installer (dist\JBL-Infinite-Setup-<arch>.exe). Run from the repo root.
# Installer needs Inno Setup 6; set $env:ISCC if ISCC.exe is in a non-standard place.
$ErrorActionPreference = 'Stop'
cargo build --release -p infinite
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$out = "dist\JBL-Infinite-windows-$arch"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\release\infinite.exe "$out\JBL-Infinite.exe"
Compress-Archive -Force "$out\*" "$out.zip"

$iscc = @($env:ISCC, "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw 'Exe built, installer skipped: Inno Setup 6 not found (winget install JRSoftware.InnoSetup)' }
# Written by crates/app/build.rs.
$ico = Get-ChildItem target\release\build -Recurse -Filter infinite.ico | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $ico) { throw 'infinite.ico not found' }
& $iscc /Qp "/DArch=$arch" "/DIconFile=$($ico.FullName)" tools\installer.iss
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Get-Item "$out\JBL-Infinite.exe", "$out.zip", "dist\JBL-Infinite-Setup-$arch.exe" | Format-Table Name, Length
