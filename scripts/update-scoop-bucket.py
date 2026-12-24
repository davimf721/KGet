#!/usr/bin/env python3
"""Puts a release's Scoop manifest into a checkout of the bucket.

    scripts/update-scoop-bucket.py [--rehearsal] <bucket/kget.json> <new kget.json> vX.Y.Z

release.yml runs it with the manifest scripts/package-manifests.py filled for
the release and a checkout of davimf721/scoop-kget. It commits nothing.

Fails without touching the bucket unless the new manifest is for that tag (the
version, every URL and one SHA-256 per URL), and refuses to move the bucket to
an older version. With --rehearsal an older version is only a warning, since a
rehearsal may run on a branch behind the last release. Running it again with the same manifest changes nothing.
Python 3 standard library only.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

VERSION = re.compile(r"\d+\.\d+\.\d+")
SHA256 = re.compile(r"[0-9a-f]{64}")


class Error(Exception):
    pass


class Older(Error):
    pass


def load(path: Path) -> dict:
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise Error(f"cannot read {path}: {e}") from None
    if not isinstance(doc, dict) or not VERSION.fullmatch(str(doc.get("version"))):
        raise Error(f"{path}: no X.Y.Z version")
    return doc


def check(doc: dict, tag: str) -> None:
    if doc["version"] != tag[1:]:
        raise Error(f"the new manifest is for {doc['version']}, not {tag}")
    base = f"https://github.com/davimf721/KGet/releases/download/{tag}/"
    try:
        arch = doc["architecture"]["64bit"]
        urls, hashes = arch["url"], arch["hash"]
    except (KeyError, TypeError):
        raise Error("the new manifest has no architecture.64bit url and hash") from None
    if not isinstance(urls, list) or not isinstance(hashes, list) or not urls or len(urls) != len(hashes):
        raise Error("the new manifest needs one hash for each url")
    for url in urls:
        if not str(url).startswith(base):
            raise Error(f"url is not a file of {tag}: {url}")
    for value in hashes:
        if not SHA256.fullmatch(str(value)):
            raise Error(f"not a lower-case SHA-256: {value}")


def update(bucket: Path, new: Path, tag: str) -> str:
    if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
        raise Error(f"tag '{tag}' is not vX.Y.Z")
    doc = load(new)
    check(doc, tag)
    current = load(bucket)["version"]
    # e.g. "Re-run failed jobs" on an old release after a newer one is out
    if [int(n) for n in current.split(".")] > [int(n) for n in tag[1:].split(".")]:
        raise Older(f"{bucket} is at {current}, newer than {tag}; not downgrading")
    data = new.read_bytes()
    if bucket.read_bytes() == data:
        return f"{bucket} is already at {tag}"
    bucket.write_bytes(data)
    return f"{bucket} updated from {current} to {tag}"


def main(argv: list[str]) -> int:
    rehearsal = argv[:1] == ["--rehearsal"]
    if rehearsal:
        argv = argv[1:]
    if len(argv) != 3:
        print("usage: update-scoop-bucket.py [--rehearsal] <bucket/kget.json> <new kget.json> <vX.Y.Z>", file=sys.stderr)
        return 2
    try:
        print(update(Path(argv[0]), Path(argv[1]), argv[2]))
    except Error as e:
        if rehearsal and isinstance(e, Older):
            print(f"::warning::{e}")
            return 0
        print(f"error: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
