# Builds the one-step installer: MedsCustoms_<version>_x64-setup.exe.
# Usage: scripts/build-installer.ps1   (from any folder)
#
# Local builds are unsigned by default. Signed releases generate Tauri updater artifacts.
param([switch]$Signed)

# Not 'Stop': Windows PowerShell turns cargo's progress on stderr into errors;
# each native step checks $LASTEXITCODE instead.
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $metadata = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE) { throw 'cargo metadata failed' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    if (!$target) { throw 'Cargo target directory was not found' }
    $triple = 'x86_64-pc-windows-msvc'

    cargo build --release --locked -p medscustoms -p medscustoms-hook
    if ($LASTEXITCODE) { throw 'cargo build medscustoms failed' }

    # Tauri bundles sidecars from src-tauri/binaries/<name>-<target triple>.exe.
    $binaries = Join-Path $root 'apps/settings/src-tauri/binaries'
    New-Item -ItemType Directory -Force $binaries -ErrorAction Stop | Out-Null
    Copy-Item (Join-Path $target 'release/medscustoms.exe') (Join-Path $binaries "medscustoms-$triple.exe") -Force -ErrorAction Stop
    # The genie's minimize hook, installed next to medscustoms.exe (a bundle resource).
    Copy-Item (Join-Path $target 'release/medscustoms_hook.dll') (Join-Path $binaries 'medscustoms_hook.dll') -Force -ErrorAction Stop

    $configs = @('--config', 'src-tauri/tauri.bundle.conf.json')
    if ($Signed) {
        $config = Get-Content -LiteralPath 'apps/settings/src-tauri/tauri.conf.json' -Raw | ConvertFrom-Json
        if (!$config.plugins.updater.pubkey -or !$env:TAURI_SIGNING_PRIVATE_KEY) {
            throw 'Configure the update public key and release signing secret before building signed releases.'
        }
        $configs += @('--config', 'src-tauri/tauri.release.conf.json')
    }

    Push-Location (Join-Path $root 'apps/settings')
    try {
        pnpm tauri build @configs
        if ($LASTEXITCODE) { throw 'tauri build failed' }
    } finally { Pop-Location }

    Get-ChildItem (Join-Path $target 'release/bundle/nsis/*-setup.exe*') |
        Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 2) } }
} finally { Pop-Location }
