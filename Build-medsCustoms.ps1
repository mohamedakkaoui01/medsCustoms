# Build the locally customized installer without starting or replacing the
# installed version. Run with Windows PowerShell on a Windows development PC.
param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
$required = @('cargo','rustc','node','pnpm','bun')
$missing = @($required | Where-Object { -not (Get-Command $_ -ErrorAction SilentlyContinue) })
if ($missing.Count -ne 0) {
    throw "Install the required development tools and reopen PowerShell. Missing: $($missing -join ', ')"
}
Push-Location $PSScriptRoot
try {
    pnpm --dir apps/settings install --frozen-lockfile
    if ($LASTEXITCODE) { throw 'Settings dependency installation failed.' }
    if (-not $SkipTests) {
        cargo test -p medscustoms-config --locked personal_defaults_match_the_saved_preferences_without_app_history
        if ($LASTEXITCODE) { throw 'Personal settings regression test failed.' }
        cargo test -p medscustoms-shell --locked geometry_tests
        if ($LASTEXITCODE) { throw 'Fullscreen geometry regression tests failed.' }
        cargo test -p medscustoms --locked games_from_launcher_libraries_are_left_out
        if ($LASTEXITCODE) { throw 'Game exclusion regression test failed.' }
    }
    & (Join-Path $PSScriptRoot 'scripts/build-installer.ps1')
    Write-Host 'Build finished. The installer is listed above; it was not launched.'
}
finally { Pop-Location }