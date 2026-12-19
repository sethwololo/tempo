# Builds the player's package: target\dist\tempo-<version>\ and its .zip, holding only what a run
# needs (the two programs, an empty replacement shaders' folder) and the licence, credits and
# README. The vendors' runtimes are not in it: the launcher's System page fetches them.
#
#   powershell -ExecutionPolicy Bypass -File scripts\dist.ps1
#
# `tempo.exe` can be built with the counts of a played session (profile-guided optimization,
# docs/notes/release-pgo.md), in two steps with the session between them:
#
#   scripts\dist.ps1 -Train -Install <folder>   builds the counting `tempo.exe` and puts it in
#                                               <folder>, an install with its runtimes (the one
#                                               there is kept beside it). Play there, then close
#                                               the game.
#   scripts\dist.ps1 -Pgo -Install <folder>     puts <folder>'s own `tempo.exe` back, builds with
#                                               the session's counts and makes the package.
#
# Without -Install, -Train only says where the counting program is: it must run from an install's
# folder, in place of its `tempo.exe`.
#
# The replacement shaders (`shaders\replace\`) are translations of the title's own programs, so
# their compiled form is not packaged; the layer translates those programs itself.

param([switch]$Train, [switch]$Pgo, [string]$Install = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$target = 'x86_64-pc-windows-msvc'
$work = Join-Path $root 'target\pgo'
$raw = Join-Path $work 'raw'
$counted = Join-Path $work 'tempo.profdata'
$kept = if ($Install) { Join-Path $Install 'tempo-before-training.exe' } else { '' }

# A build of `tempo` alone with `flags` in RUSTFLAGS, for the target by name so that build scripts
# and macros are built without them. Returns cargo's lines (its warnings are on the error stream,
# which `cmd` joins: PowerShell would stop at the first).
function Build-Tempo([string]$flags, [string]$dir, [string]$features) {
    $before = $env:RUSTFLAGS
    $env:RUSTFLAGS = $flags
    try {
        $lines = cmd /c "cargo build --profile dist -p tempo $features --target $target --target-dir $dir 2>&1"
        if ($LASTEXITCODE -ne 0) {
            $lines | Select-Object -Last 30 | ForEach-Object { Write-Host $_ }
            throw "cargo build failed ($LASTEXITCODE)"
        }
        return $lines
    } finally {
        $env:RUSTFLAGS = $before
    }
}

if ($Train) {
    if (Get-Process tempo -ErrorAction SilentlyContinue) { throw 'tempo.exe is running: close the game first' }
    if (Test-Path $raw) { Remove-Item -Recurse -Force $raw }
    New-Item -ItemType Directory -Force $raw | Out-Null
    Build-Tempo "-Cprofile-generate=$($raw -replace '\\', '/')" 'target\pgo-train' '--features pgo-flush' | Out-Null
    $counting = Join-Path $root "target\pgo-train\$target\dist\tempo.exe"
    if (-not $Install) {
        "The counting program: $counting"
        "Put it in an install's folder in place of its tempo.exe, play, close the game, then run: scripts\dist.ps1 -Pgo"
        return
    }
    $there = Join-Path $Install 'tempo.exe'
    if (-not (Test-Path $there)) { throw "$Install holds no tempo.exe" }
    if (-not (Test-Path $kept)) { Copy-Item $there $kept }
    Copy-Item $counting $there -Force
    "The counting tempo.exe is in $Install (its own is kept as tempo-before-training.exe)."
    "Play there for a few minutes (docs/notes/release-pgo.md says what), close the game, then run:"
    "  scripts\dist.ps1 -Pgo -Install `"$Install`""
    return
}

if ($Pgo) {
    if (Get-Process tempo -ErrorAction SilentlyContinue) { throw 'tempo.exe is running: close the game first' }
    if ($kept -and (Test-Path $kept)) {
        Move-Item $kept (Join-Path $Install 'tempo.exe') -Force
    }
    $counts = @(Get-ChildItem $raw -Filter *.profraw -ErrorAction SilentlyContinue)
    if ($counts.Count -eq 0) { throw "no counts in $raw : run scripts\dist.ps1 -Train and play first" }
    # The compiler's own tool, of its version (rust-toolchain.toml, `llvm-tools`).
    $tool = Join-Path (rustc --print sysroot) "lib\rustlib\$target\bin\llvm-profdata.exe"
    if (-not (Test-Path $tool)) { throw "no llvm-profdata: rustup component add llvm-tools" }
    & $tool merge -o $counted $counts.FullName
    if ($LASTEXITCODE -ne 0) { throw "llvm-profdata failed ($LASTEXITCODE)" }
    "{0} file(s) of counts, {1:N1} MB; the profile: {2:N1} MB" -f $counts.Count, (($counts | Measure-Object Length -Sum).Sum / 1MB), ((Get-Item $counted).Length / 1MB)
    $lines = Build-Tempo "-Cprofile-use=$($counted -replace '\\', '/')" 'target\pgo-use' ''
    # A function changed since the session was played takes no counts (built as without them).
    $stale = @($lines | Select-String 'hash mismatch').Count
    if ($stale -gt 0) { Write-Warning "$stale functions differ from the ones the session counted: play the session again with -Train" }
    cargo build --profile dist -p tempo-launcher
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    $programs = (Join-Path $root "target\pgo-use\$target\dist\tempo.exe"), 'target\dist\tempo-launcher.exe'
} else {
    cargo build --profile dist -p tempo -p tempo-launcher
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    $programs = 'target\dist\tempo.exe', 'target\dist\tempo-launcher.exe'
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = "tempo-$version"
$out = Join-Path $root "target\dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
New-Item -ItemType Directory -Force (Join-Path $out 'shader-replace') | Out-Null

Copy-Item $programs $out
Copy-Item README.md, LICENSE, CREDITS.md $out

$zip = Join-Path $root "target\dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
# ZipFile, not Compress-Archive, which leaves the empty folder out. One folder holding both
# programs: the launcher's update (apps/tempo-launcher/src/update.rs) refuses any other shape.
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($out, $zip, [System.IO.Compression.CompressionLevel]::Optimal, $true)

Get-ChildItem -Recurse $out | Select-Object @{n='File'; e={$_.FullName.Substring($out.Length + 1)}}, Length | Format-Table -AutoSize
"{0}: {1:N1} MB" -f $zip, ((Get-Item $zip).Length / 1MB)
"SHA256 {0}" -f (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
