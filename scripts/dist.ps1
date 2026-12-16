# Builds the player's package: target\dist\tempo-<version>\ and its .zip, holding only what a run
# needs (the two programs, an empty replacement shaders' folder) and the licence, credits and
# README. The vendors' runtimes are not in it: the launcher's System page fetches them.
#
#   powershell -ExecutionPolicy Bypass -File scripts\dist.ps1
#
# The replacement shaders (`shaders\replace\`) are translations of the title's own programs, so
# their compiled form is not packaged; the layer translates those programs itself.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --profile dist -p tempo -p tempo-launcher
if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = "tempo-$version"
$out = Join-Path $root "target\dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
New-Item -ItemType Directory -Force (Join-Path $out 'shader-replace') | Out-Null

Copy-Item target\dist\tempo.exe, target\dist\tempo-launcher.exe $out
Copy-Item README.md, LICENSE, CREDITS.md $out

$zip = Join-Path $root "target\dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
# ZipFile, not Compress-Archive, which leaves the empty folder out. One folder holding both
# programs: the launcher's update (apps/tempo-launcher/src/update.rs) refuses any other shape.
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($out, $zip, [System.IO.Compression.CompressionLevel]::Optimal, $true)

Get-ChildItem -Recurse $out | Select-Object @{n='File'; e={$_.FullName.Substring($out.Length + 1)}}, Length | Format-Table -AutoSize
"{0}: {1:N1} MB" -f $zip, ((Get-Item $zip).Length / 1MB)
