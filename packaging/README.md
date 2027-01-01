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

The Scoop bucket is updated by `release.yml` itself. The winget and AUR submissions below are manual
steps, done by the maintainer with their own accounts. CI checks the same manifests: on every pull request, winget and Scoop
against their official schemas; when the packaging changes (and always on `main`), also
`winget validate` on Windows and, in Arch Linux, `makepkg --printsrcinfo`, a real `makepkg` build
from the CI `.deb`, `namcap`, and an install with `pacman -U`.

For a manual step, start by downloading and unpacking the archive of the release:

```bash
VERSION=1.9.0
gh release download "v$VERSION" -R davimf721/KGet -p "KGet-$VERSION-package-manifests.tar.gz"
mkdir manifests && tar -xzf "KGet-$VERSION-package-manifests.tar.gz" -C manifests
```

## winget (Windows Package Manager)

Package `davimf721.KGet`, installs the MSI (machine-wide, `kget` on PATH, `kget://` links).

Status: the first submission, 1.9.0, is
[microsoft/winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773), open and in review (CLA
accepted). Until a moderator merges it, `winget install davimf721.KGet` finds nothing, and the READMEs say so.

The manifest's `PrivacyUrl`, which winget requires, is [PRIVACY.md](../PRIVACY.md) on `main`: do not move or rename
that file, and update it when KGet starts to store or send something new.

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

Status: KGet has its own bucket, [davimf721/scoop-kget](https://github.com/davimf721/scoop-kget). Users run
`scoop bucket add kget https://github.com/davimf721/scoop-kget` and `scoop install kget`.

For every release, the `Update Scoop bucket` job of `release.yml` commits the new manifest to
`bucket/kget.json` there, after the GitHub release exists. `scripts/update-scoop-bucket.py` first checks
that the manifest is for that tag and never moves the bucket to an older version. A rehearsal
(`./release.sh --rehearse`) runs the job without the token and without the push, and shows the change.

The job needs the repository secret `SCOOP_BUCKET_TOKEN`; without it, it only prints a warning. To create it:

1. On GitHub, Settings (of your account), Developer settings, Personal access tokens, Fine-grained tokens,
   Generate new token.
2. Resource owner `davimf721`; Repository access, Only select repositories, `davimf721/scoop-kget`;
   Permissions, Repository permissions, **Contents: Read and write** (Metadata: Read-only comes with it).
   Nothing else.
3. In `davimf721/KGet`, Settings, Secrets and variables, Actions, New repository secret, name
   `SCOOP_BUCKET_TOKEN`, with the token as the value.

When the token expires, the job fails: put a new token in the secret and use "Re-run failed jobs" on that run.

To update the bucket by hand, copy `scoop/kget.json` from the archive to `bucket/kget.json` in the bucket and
push. Scoop can also do it: the manifest has `checkver` and `autoupdate`, so
`& "$(scoop prefix scoop)\bin\checkver.ps1" -App kget -Dir bucket -Update` in that repository rewrites the
version and hashes.

Another option is the Extras bucket ([ScoopInstaller/Extras](https://github.com/ScoopInstaller/Extras), for apps
with a GUI): fork it, add `bucket/kget.json`, and open a pull request following its contributing guide. Its bot
updates the version afterwards through `autoupdate`.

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
right-clicks the app and chooses Open. `release.yml` can sign and notarize it instead. The
`macOS app (DMG)` job (through `.github/actions/macos-dmg`):

1. signs `KGet.app` with a Developer ID Application certificate, inside out, with the hardened
   runtime and a secure timestamp (`build-native-macos.sh`);
2. notarizes the app and staples its ticket, so the copy in Applications opens without a network
   check too;
3. builds the DMG, signs it, notarizes it and staples it.

Notarization uses an App Store Connect API key (`scripts/notarize.sh`, `notarytool --key`), the
method Apple recommends for CI: it does not depend on a personal Apple ID password and can be
revoked on its own.

It needs a membership in the Apple Developer Program and these five repository secrets
(Settings, Secrets and variables, Actions, New repository secret):

| Secret | What it is |
|--------|------------|
| `APPLE_CERTIFICATE_P12` | The Developer ID Application certificate with its private key, a `.p12` file, in base64 |
| `APPLE_CERTIFICATE_PASSWORD` | The password chosen when exporting the `.p12` |
| `APPLE_API_KEY_P8` | The App Store Connect API key, the `.p8` file: its text, or the file in base64 |
| `APPLE_API_KEY_ID` | The Key ID of that key |
| `APPLE_API_ISSUER_ID` | The Issuer ID shown above the list of keys |

### Getting each one

**The certificate** (`APPLE_CERTIFICATE_P12`, `APPLE_CERTIFICATE_PASSWORD`), on a Mac:

1. Keychain Access, Certificate Assistant, Request a Certificate From a Certificate Authority:
   your email, "Saved to disk". This creates the private key in your login keychain and a
   `.certSigningRequest` file.
2. At [developer.apple.com/account/resources/certificates](https://developer.apple.com/account/resources/certificates),
   the + button, **Developer ID Application**, upload the request, download the `.cer` and
   double-click it. Only the Account Holder of the team can create this certificate type.
3. In Keychain Access, My Certificates, right-click "Developer ID Application: <name> (<team>)",
   Export, format Personal Information Exchange (`.p12`), with a strong password. That password is
   `APPLE_CERTIFICATE_PASSWORD`.
4. `base64 -i Certificates.p12 | pbcopy` and paste it as `APPLE_CERTIFICATE_P12`. Then delete the
   `.p12` file; keep the key in the keychain (or a backup of the `.p12` somewhere safe), since a
   lost key means a new certificate.

**The API key** (`APPLE_API_KEY_P8`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`):

1. At [appstoreconnect.apple.com](https://appstoreconnect.apple.com), Users and Access,
   Integrations, App Store Connect API, Team Keys. The first time, request access to the API.
2. The + button, a name such as "KGet notarization", access **Developer**, Generate.
3. Download the `.p8` file; Apple lets you download it only once. Paste its text (or
   `base64 -i AuthKey_<id>.p8`) as `APPLE_API_KEY_P8`, then delete the file.
4. The Key ID in that row is `APPLE_API_KEY_ID`; the Issuer ID above the list is
   `APPLE_API_ISSUER_ID`.

To revoke access later, revoke the key on that page and the certificate on the developer site;
then delete the secrets, and releases go back to unsigned DMGs.

### What the workflow does with them

- **None set** (the case today): signing and notarization are skipped without an error, and the
  run shows a notice. The DMG is the same as before.
- **All five set:** every release, and every rehearsal (`./release.sh --rehearse`), signs and
  notarizes. A rehearsal is the way to try the secrets after adding them: it sends the app and the
  DMG to Apple but publishes nothing. If Apple rejects either, the job fails and prints the
  notary log.
- **Some set:** the job fails and names the missing ones, so a release never goes out unsigned by
  mistake.

The certificate is imported into a temporary keychain with a random password and the key is
written to a file in the runner's temporary folder; the last step deletes both, even when the job
fails. The test DMG of pull requests (`ci.yml`) never gets these secrets and is never signed.

## Files

| File | Used by |
|------|---------|
| `winget/*.yaml` | winget, manifest schema 1.28.0 |
| `scoop/kget.json` | Scoop |
| `aur/PKGBUILD`, `aur/.SRCINFO` | AUR (`.SRCINFO` must match `makepkg --printsrcinfo`; CI checks it) |
| `../scripts/package-manifests.py` | fills the templates |
| `../scripts/update-scoop-bucket.py` | puts the filled Scoop manifest into the bucket (tests: `scoop_bucket_test.py`) |
| `../scripts/msi-product-code.ps1` | reads the MSI ProductCode (Windows) |
| `schemas/` | copies of the winget and Scoop schemas |
| `../scripts/check-package-manifests.py` | schema check (CI) |
| `../scripts/package-schemas.sh` | checks, compares and updates `schemas/` (CI) |
| `../scripts/fake-release-manifests.sh` | fills the templates from stand-in files (CI) |
| `../.github/actions/macos-dmg/action.yml` | builds, and with the `APPLE_*` secrets signs and notarizes, the macOS DMG |
| `../scripts/notarize.sh` | notarizes and staples the app and the DMG with the API key |

When you change a template, keep `PKGBUILD` and `.SRCINFO` in step and run the CI.
