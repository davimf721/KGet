#!/usr/bin/env python3
"""Tests for scripts/update-scoop-bucket.py: python3 scripts/scoop_bucket_test.py

The manifests are the real template (packaging/scoop/kget.json) filled by
scripts/package-manifests.py, as in a release.
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def manifest(folder: Path, version: str, digit: str) -> Path:
    """The Scoop manifest of a made-up release whose files all hash to `digit`."""
    names = [f"KGet-{version}-windows-x64.msi", f"kget-{version}-windows-x64.exe",
             f"kget-{version}-windows-x64-gui.exe", f"kget_{version}_amd64.deb"]
    folder.mkdir(parents=True)
    sums = folder / "sums.txt"
    sums.write_text("".join(f"{digit * 64}  {n}\n" for n in names), encoding="utf-8")
    subprocess.run([sys.executable, "-B", str(ROOT / "scripts/package-manifests.py"), "--version", version,
                    "--sums", str(sums), "--product-code", "{00000000-0000-4000-8000-000000000001}",
                    "--out", str(folder)], check=True, stdout=subprocess.DEVNULL)
    return folder / "scoop" / "kget.json"


class UpdateScoopBucket(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.bucket = manifest(self.tmp / "bucket", "1.9.1", "a")
        self.before = self.bucket.read_bytes()

    def run_script(self, new: Path, tag: str, *options: str):
        p = subprocess.run([sys.executable, "-B", str(ROOT / "scripts/update-scoop-bucket.py"), *options,
                            str(self.bucket), str(new), tag], capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    def refuses(self, new: Path, tag: str, why: str):
        code, out = self.run_script(new, tag)
        self.assertEqual(code, 1, out)
        self.assertIn(why, out)
        self.assertEqual(self.bucket.read_bytes(), self.before, "the bucket was touched")

    def edited(self, change) -> Path:
        path = manifest(self.tmp / "new", "1.9.2", "b")
        doc = json.loads(path.read_text(encoding="utf-8"))
        change(doc)
        path.write_text(json.dumps(doc), encoding="utf-8")
        return path

    def test_new_release_and_second_run(self):
        # 1.9.10 is newer than 1.9.1 and 1.9.2: versions are not compared as text.
        for version, digit in (("1.9.2", "b"), ("1.9.10", "c")):
            new = manifest(self.tmp / version, version, digit)
            code, out = self.run_script(new, f"v{version}")
            self.assertEqual(code, 0, out)
            self.assertEqual(self.bucket.read_bytes(), new.read_bytes())
            code, out = self.run_script(new, f"v{version}")
            self.assertEqual(code, 0, out)
            self.assertIn("already at", out)

    def test_never_downgrades(self):
        self.refuses(manifest(self.tmp / "old", "1.8.10", "b"), "v1.8.10", "not downgrading")

    def test_rehearsal_of_an_older_version_only_warns(self):
        old = manifest(self.tmp / "old", "1.8.10", "b")
        code, out = self.run_script(old, "v1.8.10", "--rehearsal")
        self.assertEqual(code, 0, out)
        self.assertIn("::warning::", out)
        self.assertEqual(self.bucket.read_bytes(), self.before, "the bucket was touched")
        # Any other problem still fails a rehearsal.
        code, out = self.run_script(old, "v1.9.2", "--rehearsal")
        self.assertEqual(code, 1, out)

    def test_manifest_of_another_release(self):
        self.refuses(manifest(self.tmp / "new", "1.9.2", "b"), "v1.9.3", "not v1.9.3")

    def test_bad_tag(self):
        self.refuses(manifest(self.tmp / "new", "1.9.2", "b"), "1.9.2", "is not vX.Y.Z")

    def test_url_outside_the_release(self):
        def change(doc):
            doc["architecture"]["64bit"]["url"][1] = "https://example.com/kget-gui.exe"
        self.refuses(self.edited(change), "v1.9.2", "not a file of v1.9.2")

    def test_missing_or_bad_hash(self):
        def drop(doc):
            doc["architecture"]["64bit"]["hash"].pop()
        self.refuses(self.edited(drop), "v1.9.2", "one hash for each url")

    def test_unfilled_placeholder(self):
        def change(doc):
            doc["architecture"]["64bit"]["hash"][0] = "@EXE_SHA256@"
        self.refuses(self.edited(change), "v1.9.2", "not a lower-case SHA-256")

    def test_broken_json(self):
        path = self.tmp / "broken.json"
        path.write_text("{", encoding="utf-8")
        self.refuses(path, "v1.9.2", "cannot read")


if __name__ == "__main__":
    unittest.main()
