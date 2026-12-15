#!/usr/bin/env python3
"""Tests for scripts/changelog.py. Run: python3 scripts/changelog_test.py"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import changelog as cl  # noqa: E402

REVERSE = {
    lang: {titles[lang]: name for name, titles in cl.SECTIONS.items() if titles}
    for lang in cl.LANGUAGES
}


def version_block(text: str, version: str) -> tuple[int, int]:
    """Start and end offsets of '## [version]' up to the next '## ['."""
    m = re.search(rf"^## \[{re.escape(version)}\].*$", text, re.M)
    assert m, version
    nxt = re.search(r"^## \[", text[m.end() :], re.M)
    return m.start(), m.end() + nxt.start()


def split_block(block: str, lang: str):
    """Intro lines and {section: [entries]} of a CHANGELOG version block."""
    lines = block.split("\n")[1:]
    intro, sections, current = [], {}, None
    for line in lines:
        if line.startswith("### "):
            current = REVERSE[lang][line[4:]]
            sections[current] = []
        elif current is None:
            intro.append(line)
        elif line.startswith("- "):
            sections[current].append([line])
        elif line:
            sections[current][-1].append(line)
    intro = [l for l in intro if l]
    return intro, sections


def run(*argv: str) -> tuple[int, str, str]:
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = cl.main(list(argv))
    return code, out.getvalue(), err.getvalue()


class AssembleMatchesTodaysFormat(unittest.TestCase):
    def test_1_8_1_section_round_trips_from_two_fragments(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            frag_dir = tmp / "changelog.d"
            frag_dir.mkdir()
            expected = {}
            parts = {"a": {}, "b": {}}
            for lang, rel in cl.LANGUAGES.items():
                text = (cl.ROOT / rel).read_text(encoding="utf-8")
                if re.search(rf"^## \[{re.escape(cl.UNRELEASED[lang])}\]", text, re.M):
                    s, e = version_block(text, cl.UNRELEASED[lang])
                    text = text[:s] + text[e:]
                s, e = version_block(text, "1.8.1")
                expected[lang] = text
                (tmp / rel).parent.mkdir(parents=True, exist_ok=True)
                (tmp / rel).write_text(text[:s] + text[e:], encoding="utf-8")
                intro, sections = split_block(text[s:e], lang)
                parts["a"].setdefault("Intro", {})[lang] = intro
                # First entry of each section in fragment a, the rest in b.
                for section, entries in sections.items():
                    parts["a"].setdefault(section, {})[lang] = [l for en in entries[:1] for l in en]
                    if entries[1:]:
                        parts["b"].setdefault(section, {})[lang] = [l for en in entries[1:] for l in en]
            for name, sections in parts.items():
                body = []
                for section, langs in sections.items():
                    body += [f"## {section}", ""]
                    for lang, lines in langs.items():
                        body += [f"### {lang}"] + lines + [""]
                (frag_dir / f"kge-{name}.md").write_text("\n".join(body), encoding="utf-8")

            code, _, err = run("--dir", str(frag_dir), "--root", str(tmp), "assemble", "1.8.1", "--date", "2026-12-14")
            self.assertEqual(code, 0, err)
            for lang, rel in cl.LANGUAGES.items():
                self.assertEqual((tmp / rel).read_text(encoding="utf-8"), expected[lang], rel)
            self.assertEqual(list(frag_dir.iterdir()), [], "used fragments are deleted")


GOOD = """## Added

### en
- **Thing:** does something,
  over two lines.

### pt-BR
- **Coisa:** faz algo.

### es
- **Cosa:** hace algo.
"""


class Validation(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)

    def write(self, name: str, text: str) -> Path:
        path = self.tmp / name
        path.write_text(text, encoding="utf-8")
        return path

    def errors(self, text: str, name: str = "kge-1.md") -> str:
        self.write(name, text)
        code, _, err = run("--dir", str(self.tmp), "check")
        self.assertNotEqual(code, 0)
        return err

    def test_good_fragment_passes(self):
        self.write("kge-1.md", GOOD)
        self.write("README.md", "# not a fragment\n")
        self.assertEqual(run("--dir", str(self.tmp), "check")[0], 0)

    def test_problems_are_reported(self):
        self.assertIn("no '### es' text", self.errors(GOOD.replace("### es\n- **Cosa:** hace algo.\n", "")))
        self.assertIn("unknown section", self.errors(GOOD.replace("## Added", "## New stuff")))
        self.assertIn("emoji", self.errors(GOOD.replace("Thing", "Thing \U0001F680")))
        self.assertIn("longer than 120", self.errors(GOOD.replace("over two lines.", "x" * 130)))
        self.assertIn("different numbers of entries", self.errors(GOOD.replace("hace algo.", "hace algo.\n- otra")))
        self.assertIn("continuation lines", self.errors(GOOD.replace("  over two lines.", "over two lines.")))
        self.assertIn("trailing whitespace", self.errors(GOOD.replace("algo.\n", "algo. \n", 1)))
        self.assertIn("file name", self.errors(GOOD, name="KGE 1.md"))

    def test_only_one_intro(self):
        intro = "## Intro\n\n### en\nText.\n\n### pt-BR\nTexto.\n\n### es\nTexto.\n"
        self.write("a.md", intro)
        self.write("b.md", intro)
        code, _, err = run("--dir", str(self.tmp), "check")
        self.assertNotEqual(code, 0)
        self.assertIn("only one fragment may have an Intro", err)

    def test_natural_order_and_section_order(self):
        self.write("kge-75.md", GOOD.replace("Thing", "Second"))
        self.write("kge-9.md", GOOD.replace("Thing", "First").replace("## Added", "## Developer"))
        self.write("kge-10.md", GOOD.replace("Thing", "Middle"))
        code, out, err = run("--dir", str(self.tmp), "preview", "--version", "2.0.0", "--date", "2027-01-01")
        self.assertEqual(code, 0, err)
        en = out.split("===== ")[1]
        self.assertIn("## [2.0.0] - 2027-01-01", en)
        self.assertLess(en.index("Middle"), en.index("Second"))  # kge-10 before kge-75
        self.assertLess(en.index("### Added"), en.index("### Developer"))

    def test_assemble_refuses_unreleased_and_existing_version(self):
        self.write("kge-1.md", GOOD)
        with self.assertRaises(cl.FragmentError):
            cl.insert("# C\n\n## [Unreleased]\n\n## [1.0.0]\n", "x", "1.1.0")
        with self.assertRaises(cl.FragmentError):
            cl.insert("# C\n\n## [Sin publicar]\n\n## [1.0.0]\n", "x", "1.1.0")
        with self.assertRaises(cl.FragmentError):
            cl.insert("# C\n\n## [1.1.0] - 2026-01-01\n", "x", "1.1.0")


class RepositoryFragments(unittest.TestCase):
    def test_changelog_d_is_valid(self):
        code, _, err = run("check")
        self.assertEqual(code, 0, err)


if __name__ == "__main__":
    unittest.main()
