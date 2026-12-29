# medsCustoms

A personalized Windows desktop dock and menu bar, maintained as an independent MIT-licensed fork.

## Customized behavior

- The supplied personal appearance and behavior settings are the first-run and reset defaults. Existing app history, pins and private paths are not baked into the distribution.
- Fullscreen detection and window-focus protection changes from the customized source are retained, including game exclusions.
- Separate application identity, executable names, icon, URI scheme, startup registration and configuration directory: %APPDATA%\medsCustoms.
- Wallpapers are bundled and checked against their SHA-256 metadata. No original project website, update endpoint, publishing automation or online mascot gallery is used. Local mascot functionality remains available.
- Settings can check your own GitHub releases and install a signed update on demand after the owner configures signing. Unattended installation is disabled.

## Build on Windows

Install Rust (MSVC toolchain), Visual Studio C++ Build Tools, Node.js, pnpm, Bun and the Tauri Windows prerequisites (including WebView2). Open PowerShell in this project folder and run:

    powershell -ExecutionPolicy Bypass -File .\Build-medsCustoms.ps1

The script runs targeted tests and builds an unsigned local installer. It prints the installer path; it does not automatically launch it. These sources have not been compiled on the current computer, because the required build tools were unavailable.

Before installing or launching medsCustoms, quit the previous dock and disable its startup entry (or uninstall it). Do not run two docks that both manage the Windows taskbar. The separate settings folder is not a migration or deletion of the original application's data.

## GitHub build and update workflow

The Windows installer can be compiled on GitHub Actions without installing Rust
or MSVC on your own PC. On the **Actions** tab, run **Build Windows installer**.
A manual run produces an unsigned test installer artifact. Download it from the
successful run; it is not automatically installed or published.

### Enable signed in-app updates (owner only)

1. Install Git, GitHub CLI, Node.js and pnpm locally. Sign into the correct account
   with gh auth login. Run scripts/Initialize-ReleaseSigning.ps1 from this repo.
2. Store the private key securely outside the repository. The script creates the
   GitHub Actions secrets and adds only the public key to
   apps/settings/src-tauri/tauri.conf.json. Commit and push that public config.
   Never commit or share the private key or signing password. Do not lose them.
3. Run a manual GitHub Actions build again to produce your first updater-enabled
   installer, or tag the configured version (v0.1.56) and publish the draft.
   Previous builds without the public key need one manual installation.
4. For subsequent releases, commit your code changes, run
   scripts/Publish-Release.ps1 -Version 0.1.57 (choose the next version), and
   publish the draft release once its build and tests succeed.

The app checks only the public release manifest at
https://github.com/mohamedakkaoui01/medsCustoms/releases/latest/download/latest.json.
It uses Tauri's installer signature verification. Installing an update requires
the user's action in Settings > System > Updates. Downloaded installers are
signed with the updater key, which is different from Windows Authenticode.
## License

MIT; see LICENSE for the original copyright and permission notice. Modified branding and customizations do not remove the original contributors' copyright.