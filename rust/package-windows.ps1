# Package the native Windows build as a portable ZIP.
#
# Usage: powershell -ExecutionPolicy Bypass -File package-windows.ps1
# Produces dist\Guazzo-<version>-windows-x64.zip.

$ErrorActionPreference = "Stop"
$rustRoot = $PSScriptRoot
$appRoot = Resolve-Path (Join-Path $rustRoot "..")
$manifest = Get-Content (Join-Path $rustRoot "guazzo-app\Cargo.toml") -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not read guazzo-app version from Cargo.toml"
}
$version = $Matches[1]
$dist = Join-Path $rustRoot "dist"
$stage = Join-Path $dist "Guazzo-$version-windows-x64"
$zip = Join-Path $dist "Guazzo-$version-windows-x64.zip"

Push-Location $rustRoot
try {
    cargo build -p guazzo-app --release
} finally {
    Pop-Location
}

if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item (Join-Path $rustRoot "target\release\guazzo.exe") (Join-Path $stage "Guazzo.exe")
Copy-Item (Join-Path $rustRoot "README.md") (Join-Path $stage "README.md")
foreach ($extra in @("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.md")) {
    $path = Join-Path $appRoot $extra
    if (Test-Path $path) { Copy-Item $path (Join-Path $stage $extra) }
}

if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "Packaged $zip"
