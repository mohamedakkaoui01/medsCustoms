# After reviewing and committing all changes, create a new version and push a
# tag to build a signed draft release. No installed app is changed by this script.
param([Parameter(Mandatory=$true)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $status = git status --porcelain
    if ($LASTEXITCODE -or $status) { throw 'Commit your intended source changes first. Working tree must be clean.' }
    $meta = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $old = ($meta.packages | Where-Object name -eq 'medscustoms').version
    if ([version]$Version -le [version]$old) { throw 'Version must increase.' }
    $cfg = Get-Content apps/settings/src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
    if (!$cfg.plugins.updater.pubkey) { throw 'Configure signing first.' }
    $path = Join-Path $root 'Cargo.toml'
    $toml = [IO.File]::ReadAllText($path)
    $toml = [regex]::Replace($toml, '(?m)^version = "' + [regex]::Escape($old) + '"$', "version = `"$Version`"")
    [IO.File]::WriteAllText($path, $toml, (New-Object Text.UTF8Encoding($false)))
    cargo update --workspace
    if ($LASTEXITCODE) { throw 'Cargo.lock version update failed' }
    git add Cargo.toml Cargo.lock
    if ($LASTEXITCODE) { throw 'git add failed' }
    git commit -m "Release v$Version"
    if ($LASTEXITCODE) { throw 'Version commit failed' }
    git tag "v$Version"
    if ($LASTEXITCODE) { throw 'Tag creation failed' }
    git push origin HEAD
    if ($LASTEXITCODE) { throw 'Branch push failed' }
    git push origin "v$Version"
    if ($LASTEXITCODE) { throw 'Tag push failed' }
    Write-Host 'Review the GitHub Actions build and publish the signed draft release in GitHub Releases.'
} finally { Pop-Location }