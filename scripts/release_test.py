#!/usr/bin/env python3
"""Tests for the SECURITY.md check of release.sh: python3 scripts/release_test.py

A copy of release.sh runs with --dry-run in a folder that has only the files the
check reads, so its other checks fail and only the SECURITY.md line matters.
git, gh and curl are replaced by commands that fail: nothing leaves the machine.
"""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TABLE = "| Version | Supported |\n| --- | --- |\n"


class SupportedVersion(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        shutil.copy(ROOT / "release.sh", self.dir)
        tools = self.dir / "bin"
        tools.mkdir()
        # `git rev-parse HEAD` has to answer; everything else fails.
        for name, body in {"git": '[ "$1" = rev-parse ] && echo 0000', "gh": "exit 1", "curl": "exit 1"}.items():
            tool = tools / name
            tool.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
            tool.chmod(0o755)
        self.env = {**os.environ, "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"}

    def check(self, version: str, security: str) -> str:
        """The line release.sh prints about SECURITY.md."""
        (self.dir / "Cargo.toml").write_text(f'[package]\nversion = "{version}"\n', encoding="utf-8")
        (self.dir / "SECURITY.md").write_text(security, encoding="utf-8")
        p = subprocess.run(["bash", str(self.dir / "release.sh"), "--dry-run"], env=self.env,
                           capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
        self.assertIn("check(s) failed; nothing was started", p.stderr)
        lines = [l for l in (p.stdout + p.stderr).splitlines() if "SECURITY.md " in l]
        self.assertEqual(len(lines), 1, p.stdout + p.stderr)
        return lines[0]

    def test_a_supported_minor_version_passes(self):
        table = TABLE + "| 1.10.x          | Yes       |\n| 1.9.x and older | No        |\n"
        for version in ("1.10.0", "1.10.3"):
            self.assertEqual(self.check(version, table), "ok:      SECURITY.md lists 1.10.x as supported")

    def test_anything_else_fails(self):
        for version, rows in {
            "1.10.0": "| 1.9.x | Yes |\n| 1.8.x and older | No |\n",  # table not updated
            "1.9.0": "| 1.10.x | Yes |\n| 1.9.x | No |\n",  # listed as unsupported
            "1.1.0": "| 1.10.x | Yes |\n| 11.1.x | Yes |\n",  # only looks alike
            "2.0.0": "2.0.x is supported: Yes\n",  # not in the table
        }.items():
            minor = version.rsplit(".", 1)[0] + ".x"
            with self.subTest(version):
                line = self.check(version, TABLE + rows)
                self.assertTrue(line.startswith(f"FAILED:  SECURITY.md does not list {minor} as supported"), line)

    def test_the_real_table_has_the_current_version(self):
        version = next(l.split('"')[1] for l in (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
                       if l.startswith("version = "))
        line = self.check(version, (ROOT / "SECURITY.md").read_text(encoding="utf-8"))
        self.assertTrue(line.startswith("ok:"), line)


if __name__ == "__main__":
    unittest.main()
