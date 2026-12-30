#!/usr/bin/env bash
# Owner-only updater signing bootstrap for Fedora/Linux. Does not build the
# Windows application, create a release or publish any private signing material.
set +x
set -euo pipefail
umask 077

repo='mohamedakkaoui01/medsCustoms'
branch='main'
config_path='apps/settings/src-tauri/tauri.conf.json'
endpoint="https://github.com/$repo/releases/latest/download/latest.json"
cli_version='2.12.4' # matches apps/settings/pnpm-lock.yaml
key_dir="$HOME/.tauri"
key="$key_dir/medsCustoms.key"
password_secret='TAURI_SIGNING_PRIVATE_KEY_PASSWORD'
key_secret='TAURI_SIGNING_PRIVATE_KEY'

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
for cmd in gh node npm python3; do
    command -v "$cmd" >/dev/null || die "Install $cmd first. On Fedora: sudo dnf install gh nodejs npm python3"
done
[[ -t 0 && -t 1 ]] || die 'Run this in an interactive terminal, not CI or a pipe.'
# Never accidentally consume unrelated Tauri signing credentials or enable
# CLI CI mode (which can create a key with an empty password).
unset CI TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD
unset TAURI_PRIVATE_KEY TAURI_PRIVATE_KEY_PATH TAURI_PRIVATE_KEY_PASSWORD
scratch="$(mktemp -d)"
cleanup() {
    unset password
    rm -f -- "$scratch/config.json" "$scratch/payload.json" "$scratch/probe.txt" "$scratch/probe.txt.sig"
    rmdir -- "$scratch" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

printf 'One-time medsCustoms updater signing setup (%s).\n' "$repo"
if ! gh auth status --hostname github.com >/dev/null 2>&1; then
    printf 'Sign in to GitHub as mohamedakkaoui01 in the browser when prompted.\n'
    gh auth login --hostname github.com --git-protocol https --web
fi
owner="$(gh api --hostname github.com user --jq .login)"
[[ "$owner" == 'mohamedakkaoui01' ]] || die "Wrong GitHub account: $owner. Switch to mohamedakkaoui01 first."
secrets="$(gh secret list --repo "$repo" --app actions --json name --jq '.[].name')" ||
    die 'Cannot list repository Actions secrets. Confirm your GitHub account has repository admin access.'
has_secret() { grep -Fxq -- "$1" <<<"$secrets"; }

read_config() {
    gh api --hostname github.com "repos/$repo/contents/$config_path?ref=$branch" > "$scratch/config.json"
}
read_config
configured_key="$(python3 - "$scratch/config.json" <<'PY'
import base64, json, sys
response = json.load(open(sys.argv[1], encoding="utf-8"))
cfg = json.loads(base64.b64decode(response["content"]))
print(cfg.get("plugins", {}).get("updater", {}).get("pubkey") or "")
PY
)"
if [[ -n "$configured_key" ]] && has_secret "$key_secret" && has_secret "$password_secret"; then
    if python3 - "$scratch/config.json" "$endpoint" <<'PY'
import base64, json, sys
cfg = json.loads(base64.b64decode(json.load(open(sys.argv[1]))["content"]))
sys.exit(cfg["plugins"]["updater"].get("endpoints") != [sys.argv[2]])
PY
    then
        printf 'Signing is already configured and both Actions secrets exist. No keys or secrets changed.\n'
        [[ -f "$key" ]] || printf 'Keep the original signing key and its password safely backed up. Do not generate a replacement.\n'
        exit 0
    fi
fi

# Never silently replace an existing signing identity.
if [[ -e "$key" || -e "$key.pub" || -L "$key" || -L "$key.pub" ]]; then
    [[ -f "$key" && -f "$key.pub" && ! -L "$key" && ! -L "$key.pub" ]] ||
        die "Incomplete or unsafe keypair at $key. Restore both original files from backup."
    chmod 600 "$key" "$key.pub"
    if [[ -n "$configured_key" && "$(cat "$key.pub")" != "$configured_key" ]]; then
        die 'The local public key differs from the repository key. Restore the original key; never rotate automatically.'
    fi
    printf 'Existing keypair found. This script will reuse it, not overwrite it.\n'
else
    if [[ -n "$configured_key" ]] || has_secret "$key_secret" || has_secret "$password_secret"; then
        die 'GitHub already has signing configuration or secrets. Restore the original keypair before continuing; no new key generated.'
    fi
    printf 'A permanent update-signing key will be generated in %s (outside the repository).\n' "$key_dir"
    printf 'Keep the key file and its password in a private secure backup. Losing them prevents future updates.\n'
fi

printf 'Continue configuring signing in %s? [y/N] ' "$repo"
IFS= read -r consent
[[ "$consent" == 'y' || "$consent" == 'Y' ]] || die 'Cancelled without changing GitHub.'
if [[ ! -f "$key" ]]; then
    mkdir -p -- "$key_dir"
    chmod 700 "$key_dir"
    printf '\nChoose a strong, non-empty signing password in the Tauri prompt.\n'
    npm exec --yes --package "@tauri-apps/cli@$cli_version" -- tauri signer generate -w "$key"
    [[ -s "$key" && -s "$key.pub" ]] || die 'Tauri did not create both signing files.'
    chmod 600 "$key" "$key.pub"
fi

public="$(cat "$key.pub")"
[[ -n "$public" ]] || die 'Empty public key.'
if [[ -n "$configured_key" && "$public" != "$configured_key" ]]; then
    die 'Public key differs from the repository signing identity.'
fi

# Validate that the entered password really decrypts the key BEFORE putting
# any secret in GitHub. The test file and signature are disposable.
printf '\nRe-enter the SAME signing password (input hidden): '
IFS= read -r -s password
printf '\n'
[[ -n "$password" ]] || die 'A non-empty signing password is required.'
printf 'medsCustoms signing setup verification\n' > "$scratch/probe.txt"
if ! TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$password" npm exec --yes --package "@tauri-apps/cli@$cli_version" -- tauri signer sign -f "$key" "$scratch/probe.txt" >/dev/null; then
    die 'Signing verification failed. Retry with the correct key password. GitHub credentials have not been changed.'
fi
# Minisign public keys contain a two-byte algorithm and an eight-byte key ID;
# the signature contains the same ID. Reject mismatched local keypair files.
python3 - "$key.pub" "$scratch/probe.txt.sig" <<'PY'
import base64, pathlib, sys

def decode_box(path):
    lines = base64.b64decode(pathlib.Path(path).read_text().strip(), validate=True).decode("utf-8").splitlines()
    if len(lines) < 2 or not lines[0].startswith("untrusted comment:"):
        raise ValueError("Invalid minisign box")
    return base64.b64decode(lines[1], validate=True)

try:
    key, sig = map(decode_box, sys.argv[1:])
    if len(key) != 42 or len(sig) != 74 or key[2:10] != sig[2:10]:
        raise ValueError("Public key and signature key IDs differ")
except Exception as e:
    sys.exit(f"Signing keypair validation failed: {e}")
PY

# Reload the file before updating so concurrent edits to unrelated settings
# are preserved; the Contents API's blob SHA prevents lost updates.
read_config
python3 - "$scratch/config.json" "$key.pub" "$scratch/payload.json" "$endpoint" "$branch" <<'PY'
import base64, json, pathlib, sys
source, pub_path, payload = map(pathlib.Path, sys.argv[1:4])
response = json.loads(source.read_text())
config = json.loads(base64.b64decode(response["content"]))
public = pub_path.read_text().strip()
plugins = config.setdefault("plugins", {})
updater = plugins.get("updater", {})
if updater.get("pubkey") and updater["pubkey"] != public:
    sys.exit("Someone configured a different key while setup was running. Stopping before uploading secrets.")
updater["pubkey"] = public
updater["endpoints"] = [sys.argv[4]]
updater.setdefault("windows", {})["installMode"] = "passive"
plugins["updater"] = updater
new_bytes = (json.dumps(config, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
request = {
    "message": "Configure medsCustoms public updater signing key",
    "sha": response["sha"],
    "branch": sys.argv[5],
    "content": base64.b64encode(new_bytes).decode("ascii"),
}
payload.write_text(json.dumps(request), encoding="utf-8")
PY

secrets="$(gh secret list --repo "$repo" --app actions --json name --jq '.[].name')"
if has_secret "$key_secret" || has_secret "$password_secret"; then
    printf 'Existing Actions signing secret(s) detected. Update them using this verified local keypair? [y/N] '
    IFS= read -r consent
    [[ "$consent" == 'y' || "$consent" == 'Y' ]] || die 'Cancelled before changing credentials.'
fi
printf 'Uploading the encrypted signing key and password to GitHub Actions secrets...\n'
gh secret set "$key_secret" --repo "$repo" --app actions < "$key"
printf '%s' "$password" | gh secret set "$password_secret" --repo "$repo" --app actions
unset password
printf 'Committing only the public key and updater endpoint...\n'
gh api --hostname github.com --method PUT "repos/$repo/contents/$config_path" --input "$scratch/payload.json" >/dev/null

# Check both names and the committed public key, never print secret values.
secrets="$(gh secret list --repo "$repo" --app actions --json name --jq '.[].name')"
has_secret "$key_secret" && has_secret "$password_secret" || die 'Actions secret verification failed.'
read_config
python3 - "$scratch/config.json" "$key.pub" "$endpoint" <<'PY'
import base64, json, pathlib, sys
c = json.loads(base64.b64decode(json.load(open(sys.argv[1]))["content"]))
u = c.get("plugins", {}).get("updater", {})
assert u.get("pubkey") == pathlib.Path(sys.argv[2]).read_text().strip(), "Published public key does not match"
assert u.get("endpoints") == [sys.argv[3]], "Published endpoint does not match"
PY
printf '\nSUCCESS: GitHub Actions secrets and the public updater key are configured.\n'
printf 'Back up %s and %s safely, and keep the signing password in your password manager.\n' "$key" "$key.pub"
printf 'No installer was built and no release was created. Tell me setup succeeded so I can verify the repository.\n'
