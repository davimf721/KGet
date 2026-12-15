#!/usr/bin/env python3
"""Checks the manifests written by scripts/package-manifests.py against the
official JSON schemas of winget (1.28.0) and Scoop, plus a few rules the
schemas do not cover.

    scripts/check-package-manifests.py --out manifests/ --schemas schemas/

--schemas holds manifest.{version,installer,defaultLocale}.1.28.0.json from
microsoft/winget-cli and schema.json from ScoopInstaller/Scoop, saved as
scoop.schema.json (CI downloads them at pinned commits and checks their
SHA-256). Needs the jsonschema and PyYAML packages.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import jsonschema
import yaml


class NoDates(yaml.SafeLoader):
    """winget's ReleaseDate is a string in the schema; YAML would make it a date."""


NoDates.yaml_implicit_resolvers = {
    k: [(tag, rx) for tag, rx in v if tag != "tag:yaml.org,2002:timestamp"]
    for k, v in yaml.SafeLoader.yaml_implicit_resolvers.items()
}

WINGET = {
    ".yaml": "version",
    ".installer.yaml": "installer",
    ".locale.en-US.yaml": "defaultLocale",
}


def validate(doc, schema_path: Path, label: str) -> list[str]:
    schema = json.loads(schema_path.read_text(encoding="utf-8"))
    cls = jsonschema.validators.validator_for(schema)
    v = cls(schema, format_checker=cls.FORMAT_CHECKER)
    return [f"{label}: {'/'.join(map(str, e.absolute_path)) or '(top)'}: {e.message}" for e in v.iter_errors(doc)]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--schemas", required=True, type=Path)
    args = ap.parse_args()
    errors: list[str] = []

    winget_dirs = sorted(args.out.glob("winget/manifests/d/davimf721/KGet/*"))
    if len(winget_dirs) != 1:
        errors.append(f"expected one winget version folder, found {len(winget_dirs)}")
    for folder in winget_dirs:
        docs = {}
        for suffix, kind in WINGET.items():
            path = folder / f"davimf721.KGet{suffix}"
            text = path.read_text(encoding="utf-8")
            doc = yaml.load(text, Loader=NoDates)
            docs[kind] = doc
            errors += validate(doc, args.schemas / f"manifest.{kind}.1.28.0.json", path.name)
            if doc.get("PackageVersion") != folder.name:
                errors.append(f"{path.name}: PackageVersion {doc.get('PackageVersion')} is not the folder {folder.name}")
        ids = {d.get("PackageIdentifier") for d in docs.values()}
        if ids != {"davimf721.KGet"}:
            errors.append(f"winget: PackageIdentifier differs between files: {sorted(map(str, ids))}")

    scoop = args.out / "scoop" / "kget.json"
    doc = json.loads(scoop.read_text(encoding="utf-8"))
    errors += validate(doc, args.schemas / "scoop.schema.json", "scoop/kget.json")
    arch = doc["architecture"]["64bit"]
    if len(arch["url"]) != len(arch["hash"]):
        errors.append("scoop/kget.json: url and hash lists differ in length")
    if any(not re.fullmatch(r"[0-9a-f]{64}", h) for h in arch["hash"]):
        errors.append("scoop/kget.json: a hash is not a lower-case SHA-256")

    for path in args.out.rglob("*"):
        if path.is_file() and re.search(r"@[A-Z0-9_]+@", path.read_text(encoding="utf-8")):
            errors.append(f"{path.relative_to(args.out)}: has an unfilled @PLACEHOLDER@")

    for e in errors:
        print(f"error: {e}", file=sys.stderr)
    if errors:
        return 1
    print("winget and Scoop manifests match their schemas")
    return 0


if __name__ == "__main__":
    sys.exit(main())
