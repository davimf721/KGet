# Package-manager manifests

`packaging/winget/`, `packaging/scoop/` and `packaging/aur/` hold templates with `@PLACEHOLDERS@`.
For every release, `release.yml` fills them with `scripts/package-manifests.py` (version, URLs, the
SHA-256 of each file from `SHA256SUMS-<version>.txt`, the MSI's ProductCode) and attaches the result
to the release as `KGet-<version>-package-manifests.tar.gz`:

```
winget/manifests/d/davimf721/KGet/<version>/   three winget manifests
scoop/kget.json                                Scoop manifest
aur/PKGBUILD, aur/.SRCINFO                     AUR package kget-bin
```

Nothing is published automatically. Each submission below is a manual step, done by the maintainer
with their own accounts. CI checks the same manifests: on every pull request, winget and Scoop
against their official schemas; when the packaging changes (and always on `main`), also
`winget validate` on Windows and, in Arch Linux, `makepkg --printsrcinfo`, a real `makepkg` build
from the CI `.deb`, `namcap`, and an install with `pacman -U`.

Start each time by downloading and unpacking the archive of the release:

```bash
VERSION=1.9.0
gh release download "v$VERSION" -R davimf721/KGet -p "KGet-$VERSION-package-manifests.tar.gz"
mkdir manifests && tar -xzf "KGet-$VERSION-package-manifests.tar.gz" -C manifests
```

## winget (Windows Package Manager)

Package `davimf721.KGet`, installs the MSI (machine-wide, `kget` on PATH, `kget://` links).

First release:

1. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) on GitHub.
2. On Windows, check the manifests and try them:
   ```powershell
   winget validate --manifest manifests\winget\manifests\d\davimf721\KGet\1.9.0
   winget settings --enable LocalManifestFiles
   winget install --manifest manifests\winget\manifests\d\davimf721\KGet\1.9.0
   ```
3. Copy the folder `manifests/winget/manifests/d/davimf721/KGet/<version>` to the same path in your
   fork, commit on a new branch and open a pull request to `microsoft/winget-pkgs`. Its bots
   validate, install the package in a sandbox and report on the pull request; a moderator merges it.

Later releases: the same steps with the new folder. Alternatively, `wingetcreate submit <folder>`
(from [winget-create](https://github.com/microsoft/winget-create)) opens the pull request for you.

## Scoop

Scoop installs from buckets (git repositories of manifests). Two options:

- **Your own bucket** (no review, available at once): create a repository, for example
  `davimf721/scoop-kget`, with `bucket/kget.json` from the archive. Users run
  `scoop bucket add kget https://github.com/davimf721/scoop-kget` and `scoop install kget`. For
  later releases, copy the new `kget.json` from the archive and push, or let Scoop update it: the
  manifest has `checkver` and `autoupdate`, so
  `& "$(scoop prefix scoop)\bin\checkver.ps1" -App kget -Dir bucket -Update` in that repository
  rewrites the version and hashes.
- **The Extras bucket** ([ScoopInstaller/Extras](https://github.com/ScoopInstaller/Extras), for apps
  with a GUI): fork it, add `bucket/kget.json`, and open a pull request following its
  contributing guide. Its bot updates the version afterwards through `autoupdate`.

Test locally first: `scoop install .\manifests\scoop\kget.json`.

The manifest installs `kget.exe` (on PATH through a Scoop shim) and `kget-gui.exe` (Start menu
shortcut "KGet" under Scoop Apps). Unlike the MSI (and so winget), it does not register `kget://`
links, which the browser extension uses; the manifest's notes say so. It uses the loose `.exe` files of the release rather than the
`.zip` files: each zip has a folder named after the version, and the CLI and app zips both carry
the same README and LICENSE, which would collide in one app folder.

## AUR (Arch Linux)

Package `kget-bin`, built from the release `.deb` (command line, desktop app, menu entry, icon,
`kget://` handler).

First release:

1. Create an account on [aur.archlinux.org](https://aur.archlinux.org) and add your SSH public key
   in "My Account".
2. Clone the (still empty) package repository, add the two files and push:
   ```bash
   git clone ssh://aur@aur.archlinux.org/kget-bin.git
   cp manifests/aur/PKGBUILD manifests/aur/.SRCINFO kget-bin/
   cd kget-bin
   makepkg -si          # optional: build and install it on an Arch machine first
   git add PKGBUILD .SRCINFO
   git commit -m "kget-bin 1.9.0-1"
   git push
   ```

Later releases: copy the two new files over, commit and push. Edit `pkgrel` only for a change to the
package itself with the same KGet version (then regenerate `.SRCINFO` with
`makepkg --printsrcinfo > .SRCINFO`).

## Flathub

Not prepared yet. A Flathub app needs more than a manifest:

- **A source build.** Flathub expects open-source apps to build from source. For Rust that means
  the `org.freedesktop.Sdk.Extension.rust-stable` extension and a `cargo-sources.json` generated
  from `Cargo.lock` with `flatpak-cargo-generator.py` (one entry per crate, regenerated whenever the
  lock file changes).
- **An app ID and AppStream metadata.** `io.github.davimf721.KGet`, plus a `metainfo.xml` with a
  description, screenshots, releases and a content rating; the `.desktop` file and icon renamed to
  that ID.
- **Sandbox decisions.** Network access, write access to the download folder (or the document
  portal), the D-Bus names for the tray (`org.kde.StatusNotifierWatcher`) and notifications, and the
  `kget://` handler. Features that run host programs (yt-dlp, the system torrent app, 7z for
  `--extract`) do not work in the sandbox unless those tools are bundled in the Flatpak.
- **The submission.** A pull request to `flathub/flathub` with the manifest; after review Flathub
  creates a repository for the app, maintained there.

## macOS signing and notarization

The release DMG is ad-hoc signed and not notarized, so macOS blocks the first open until the user
right-clicks the app and chooses Open. `release.yml` can sign and notarize it instead: the
`macOS app (DMG)` job (through `.github/actions/macos-dmg`) signs `KGet.app` with a Developer ID
Application certificate, with the hardened runtime and a secure timestamp, then signs the DMG,
sends it to Apple's notary service with `notarytool`, and staples the ticket with `stapler`.

It needs a membership in the Apple Developer Program and these five repository secrets
(Settings, Secrets and variables, Actions):

| Secret | What it is |
|--------|------------|
| `APPLE_CERTIFICATE_P12` | The Developer ID Application certificate with its private key, exported from Keychain Access as a `.p12` file, in base64 (`base64 -i cert.p12 \| pbcopy`) |
| `APPLE_CERTIFICATE_PASSWORD` | The password chosen when exporting the `.p12` |
| `APPLE_ID` | The Apple ID (email) of the developer account |
| `APPLE_TEAM_ID` | The Team ID, shown in the developer account under Membership details |
| `APPLE_APP_PASSWORD` | An app-specific password for that Apple ID, created at account.apple.com (Sign-In and Security) |

- **None set** (the case today): signing and notarization are skipped without an error, and the
  run shows a notice. The DMG is the same as before.
- **All five set:** every release, and every rehearsal (`./release.sh --rehearse`), signs and
  notarizes. A rehearsal is the way to try the secrets: it sends the DMG to Apple but publishes
  nothing. If Apple rejects it, the job fails and prints the notary log.
- **Some set:** the job fails and names the missing ones, so a release never goes out unsigned by
  mistake.

The test DMG of pull requests (`ci.yml`) never gets these secrets and is never signed.

## Files

| File | Used by |
|------|---------|
| `winget/*.yaml` | winget, manifest schema 1.28.0 |
| `scoop/kget.json` | Scoop |
| `aur/PKGBUILD`, `aur/.SRCINFO` | AUR (`.SRCINFO` must match `makepkg --printsrcinfo`; CI checks it) |
| `../scripts/package-manifests.py` | fills the templates |
| `../scripts/msi-product-code.ps1` | reads the MSI ProductCode (Windows) |
| `../scripts/check-package-manifests.py` | schema check (CI) |
| `../scripts/fake-release-manifests.sh` | fills the templates from stand-in files (CI) |
| `../.github/actions/macos-dmg/action.yml` | builds, and with the `APPLE_*` secrets signs and notarizes, the macOS DMG |

When you change a template, keep `PKGBUILD` and `.SRCINFO` in step and run the CI.
