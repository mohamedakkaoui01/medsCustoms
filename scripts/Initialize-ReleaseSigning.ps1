# Owner-only, one-time setup. Requires GitHub CLI, Git, Node.js and pnpm.
# Run from your authenticated Windows terminal, not in GitHub Actions.
# Never copy the private key to the project or chat.
param([string]$Repository = 'mohamedakkaoui01/medsCustoms')
$ErrorActionPreference = 'Stop'
if ($Repository -cne 'mohamedakkaoui01/medsCustoms') { throw 'Unexpected repository' }
foreach ($tool in @('gh','git','pnpm','node')) {
    if (!(Get-Command $tool -ErrorAction SilentlyContinue)) { throw "Install $tool first." }
}
$root = Split-Path -Parent $PSScriptRoot
$cfgPath = Join-Path $root 'apps/settings/src-tauri/tauri.conf.json'
$config = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
if ($config.plugins.updater.pubkey) { throw 'A public updater key is already configured. Do not rotate it unless you have planned a manual migration.' }
gh auth status
if ($LASTEXITCODE) { throw 'Run gh auth login first.' }
$owner = gh api user --jq .login
if ($LASTEXITCODE -or $owner -cne 'mohamedakkaoui01') { throw 'Sign in with the correct GitHub account first.' }
$keyDir = Join-Path $env:USERPROFILE '.tauri'
New-Item -ItemType Directory -Force $keyDir | Out-Null
$key = Join-Path $keyDir 'medsCustoms.key'
if (Test-Path -LiteralPath $key) { throw "Existing key found at $key; do not overwrite it. Keep that key and configure GitHub manually." }
Write-Host 'This generates your permanent signing key. Choose a strong password, back up the key securely and never commit the private key.'
if ((Read-Host 'Generate and store your signing key in this repository''s Actions secrets? (y/n)') -notmatch '^[Yy]$') { throw 'Cancelled' }
Push-Location (Join-Path $root 'apps/settings')
try {
    pnpm install --frozen-lockfile
    if ($LASTEXITCODE) { throw 'Dependency installation failed' }
    pnpm tauri signer generate -w $key
    if ($LASTEXITCODE) { throw 'Signing key generation failed' }
} finally { Pop-Location }
$public = (Get-Content -LiteralPath "$key.pub" -Raw).Trim()
if (!$public) { throw 'Missing public key' }
# Standard input sends the key to the repository secret without writing it to a terminal log.
Get-Content -LiteralPath $key -Raw | gh secret set TAURI_SIGNING_PRIVATE_KEY --repo $Repository
if ($LASTEXITCODE) { throw 'Unable to configure private signing key secret' }
Write-Host 'Enter the same signing password in the next hidden prompt; do not put it in the command line.'
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo $Repository
if ($LASTEXITCODE) { throw 'Unable to configure signing-key password secret' }
$config.plugins | Add-Member -Force -NotePropertyName updater -NotePropertyValue ([pscustomobject]@{
    pubkey = $public
    endpoints = @("https://github.com/$Repository/releases/latest/download/latest.json")
    windows = [pscustomobject]@{ installMode = 'passive' }
})
[IO.File]::WriteAllText($cfgPath, ($config | ConvertTo-Json -Depth 30), (New-Object Text.UTF8Encoding($false)))
Write-Host 'Public key written to tauri.conf.json. Commit and push that file before tagging your first signed release.'
Write-Host "Private key is stored outside the repo: $key. Back it up securely."