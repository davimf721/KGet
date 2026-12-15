#!/usr/bin/env python3
"""Fills the package-manager manifests in packaging/ for one release.

    scripts/package-manifests.py --version X.Y.Z --sums SHA256SUMS-X.Y.Z.txt \\
        --product-code '{GUID}' --out manifests/

Reads the SHA-256 of each release file from the release's SHA256SUMS file and
writes, under --out:

    winget/manifests/d/davimf721/KGet/X.Y.Z/  the three winget manifests, in
                                              the folder winget-pkgs expects
    scoop/kget.json                           Scoop manifest
    aur/PKGBUILD, aur/.SRCINFO                AUR package kget-bin

Nothing is published: packaging/README.md says how to submit each one.
--product-code is the MSI's ProductCode (scripts/msi-product-code.ps1 reads it
on Windows; WiX makes a new one for every build). Python 3 standard library
only.
"""

from __future__ import annotations

import argparse
import datetime
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLACEHOLDER = re.compile(r"@[A-Z0-9_]+@")
GUID = re.compile(r"^\{[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}\}$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")

# Release file for each placeholder; {v} is the version.
FILES = {
    "MSI": "KGet-{v}-windows-x64.msi",
    "EXE": "kget-{v}-windows-x64.exe",
    "GUI_EXE": "kget-{v}-windows-x64-gui.exe",
    "DEB": "kget_{v}_amd64.deb",
}

# template (relative to packaging/) -> output (relative to --out; {v} is the version)
OUTPUTS = {
    "winget/davimf721.KGet.yaml": "winget/manifests/d/davimf721/KGet/{v}/davimf721.KGet.yaml",
    "winget/davimf721.KGet.installer.yaml": "winget/manifests/d/davimf721/KGet/{v}/davimf721.KGet.installer.yaml",
    "winget/davimf721.KGet.locale.en-US.yaml": "winget/manifests/d/davimf721/KGet/{v}/davimf721.KGet.locale.en-US.yaml",
    "scoop/kget.json": "scoop/kget.json",
    "aur/PKGBUILD": "aur/PKGBUILD",
    "aur/.SRCINFO": "aur/.SRCINFO",
}


class Error(Exception):
    pass


def read_sums(path: Path) -> dict[str, str]:
    sums = {}
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        parts = line.split()
        if len(parts) != 2 or not SHA256.match(parts[0].lower()):
            raise Error(f"{path.name}:{n}: expected '<sha256>  <file>', got {line!r}")
        sums[parts[1].lstrip("*")] = parts[0].lower()
    return sums


def values(version: str, tag: str, sums: dict[str, str], product_code: str, date: str) -> dict[str, str]:
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise Error(f"version must be X.Y.Z, got {version!r}")
    code = product_code.strip().upper()
    if not code.startswith("{"):
        code = "{" + code + "}"
    if not GUID.match(code):
        raise Error(f"product code must be a GUID like {{8A06B35A-...}}, got {product_code!r}")
    try:
        datetime.date.fromisoformat(date)
    except ValueError:
        raise Error(f"release date must be YYYY-MM-DD, got {date!r}") from None
    out = {"VERSION": version, "TAG": tag, "PRODUCT_CODE": code, "RELEASE_DATE": date}
    base = f"https://github.com/davimf721/KGet/releases/download/{tag}"
    missing = []
    for key, pattern in FILES.items():
        name = pattern.format(v=version)
        if name not in sums:
            missing.append(name)
            continue
        out[f"{key}_SHA256"] = sums[name]
        out[f"{key}_URL"] = f"{base}/{name}"
    if missing:
        raise Error("not in the SHA256SUMS file: " + ", ".join(missing))
    # winget-pkgs writes installer hashes in upper case.
    out["MSI_SHA256"] = out["MSI_SHA256"].upper()
    return out


def fill(text: str, vals: dict[str, str], name: str) -> str:
    def sub(m: re.Match) -> str:
        key = m.group(0).strip("@")
        if key not in vals:
            raise Error(f"{name}: unknown placeholder {m.group(0)}")
        return vals[key]

    return PLACEHOLDER.sub(sub, text)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--version", required=True, help="release version, X.Y.Z")
    ap.add_argument("--tag", help="release tag (default: vX.Y.Z)")
    ap.add_argument("--sums", required=True, type=Path, help="the release's SHA256SUMS file")
    ap.add_argument("--product-code", required=True, help="ProductCode of the release MSI")
    ap.add_argument("--release-date", default=datetime.datetime.now(datetime.timezone.utc).date().isoformat())
    ap.add_argument("--out", required=True, type=Path, help="folder to write the manifests into")
    ap.add_argument("--templates", type=Path, default=ROOT / "packaging", help=argparse.SUPPRESS)
    args = ap.parse_args(argv)
    try:
        vals = values(args.version, args.tag or f"v{args.version}", read_sums(args.sums), args.product_code,
                      args.release_date)
        rendered = {}
        for template, output in OUTPUTS.items():
            text = (args.templates / template).read_text(encoding="utf-8")
            rendered[args.out / output.format(v=args.version)] = fill(text, vals, template)
    except (Error, OSError) as e:
        print(f"package-manifests: {e}", file=sys.stderr)
        return 1
    for path, text in rendered.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print(path.relative_to(args.out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
