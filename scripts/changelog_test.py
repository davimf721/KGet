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
                # Only 1.8.1 and older: drop what is above it (the unreleased
                # section, 1.8.2 and later releases), so 1.8.1 is the newest
                # section and assemble puts it back in the same place.
                s, _ = version_block(text, "1.8.1")
                first = re.search(r"^## \[", text, re.M).start()
                text = text[:first] + text[s:]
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

    def test_assemble_refuses_an_existing_version_and_unknown_headings(self):
        frag = cl.parse(self.write("kge-1.md", GOOD))
        with self.assertRaises(cl.FragmentError):
            cl.assemble_text("# C\n\n## [1.1.0] - 2026-01-01\n", [frag], "en", "## [1.1.0] - x", "1.1.0")
        with self.assertRaises(cl.FragmentError):
            cl.assemble_text("# C\n\n## [Unreleased]\n\n### Misc\n- a\n\n## [1.0.0]\n", [frag], "en", "h", "1.1.0")

    def test_hidden_and_backup_files_are_not_fragments(self):
        self.write("kge-1.md", GOOD)
        for name in (".DS_Store", "._kge-1.md", "kge-1.md~", ".kge-1.md.swp", "kge-1.md.swp"):
            (self.tmp / name).write_bytes(b"\x00\x01 not a fragment")
        code, out, err = run("--dir", str(self.tmp), "list")
        self.assertEqual((code, out), (0, "kge-1.md\n"), err)
        self.assertEqual(run("--dir", str(self.tmp), "check")[0], 0)

    def test_crlf_is_reported(self):
        (self.tmp / "kge-1.md").write_bytes(GOOD.replace("\n", "\r\n").encode())
        code, _, err = run("--dir", str(self.tmp), "check")
        self.assertNotEqual(code, 0)
        self.assertIn("CRLF", err)


class MergeIntoTheRealUnreleasedSection(unittest.TestCase):
    """While the CHANGELOGs still have an unreleased section, assemble keeps
    its entries, adds the fragments' entries after them and renames it."""

    def test_assemble_over_todays_changelogs(self):
        frag_text = GOOD + "\n" + GOOD.replace("## Added", "## Developer").replace("Thing", "Tool")
        frag_text = frag_text.replace("## Added", "## Intro\n\n### en\nIntro.\n\n### pt-BR\nIntro pt.\n\n### es\nIntro es.\n\n## Added", 1)
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "changelog.d").mkdir()
            (tmp / "changelog.d" / "kge-1.md").write_text(frag_text, encoding="utf-8")
            frag = cl.parse(tmp / "changelog.d" / "kge-1.md")
            # A version no CHANGELOG has, so the test does not depend on the
            # latest release: assemble refuses a version that already exists.
            version = "99.0.0"
            originals = {}
            for lang, rel in cl.LANGUAGES.items():
                text = (cl.ROOT / rel).read_text(encoding="utf-8")
                self.assertNotIn(f"## [{version}]", text, rel)
                if cl.unreleased_span(text) is None:
                    # Entries now live in fragments: turn the latest release
                    # into the unreleased section to have a real one to merge into.
                    text = re.sub(r"^## \[\d[^\n]*", f"## [{cl.UNRELEASED[lang]}]", text, count=1, flags=re.M)
                originals[lang] = text
                (tmp / rel).parent.mkdir(parents=True, exist_ok=True)
                (tmp / rel).write_text(originals[lang], encoding="utf-8")
            code, _, err = run("--dir", str(tmp / "changelog.d"), "--root", str(tmp), "assemble", version, "--date", "2027-01-15")
            self.assertEqual(code, 0, err)
            for lang, rel in cl.LANGUAGES.items():
                old = originals[lang]
                new = (tmp / rel).read_text(encoding="utf-8")
                span = cl.unreleased_span(old)
                if span is None:
                    self.skipTest(f"{rel} has no unreleased section any more")
                start, end = span
                heading = f"## [{version}] - 2027-01-15"
                self.assertTrue(new.startswith(old[:start] + heading + "\n"), rel)
                tail = old[end:]
                self.assertTrue(new.endswith(tail), f"{rel}: the released versions changed")
                block = new[start : len(new) - len(tail)]
                # Without the fragment's lines, the block is the old one renamed.
                frag_lines = {l for langs in frag.sections.values() for l in langs[lang] if l}
                titles = {cl.SECTIONS[s][lang] for s in ("Added", "Developer")}
                kept = [l for l in block.split("\n") if l not in frag_lines]
                old_block = old[start:end].split("\n")
                old_block[0] = heading
                # A section heading may be new (only in the fragment) or a blank
                # line may separate the intro; compare without them.
                norm = lambda ls: [l for l in ls if l and not (l.startswith("### ") and l[4:] in titles)]
                self.assertEqual(norm(kept), norm(old_block), rel)
                # Fragment entries come right after the existing entries of their section.
                added = cl.SECTIONS["Added"][lang]
                section_text = block.split(f"### {added}\n", 1)[1].split("\n### ", 1)[0]
                self.assertTrue(section_text.rstrip("\n").endswith(frag.sections["Added"][lang][-1]), rel)
                self.assertNotIn(f"## [{cl.UNRELEASED[lang]}]", new, rel)
            self.assertEqual(list((tmp / "changelog.d").iterdir()), [])


class NoFragments(unittest.TestCase):
    def test_renames_unreleased_sections_when_there_are_no_fragments(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "changelog.d").mkdir()
            for lang, rel in cl.LANGUAGES.items():
                (tmp / rel).parent.mkdir(parents=True, exist_ok=True)
                (tmp / rel).write_text(f"# C\n\n## [{cl.UNRELEASED[lang]}]\n\n### {cl.SECTIONS['Fixed'][lang]}\n- a\n\n## [1.0.0] - 2026-01-01\n", encoding="utf-8")
            code, _, err = run("--dir", str(tmp / "changelog.d"), "--root", str(tmp), "assemble", "1.0.1", "--date", "2026-02-01")
            self.assertEqual(code, 0, err)
            for lang, rel in cl.LANGUAGES.items():
                self.assertEqual(
                    (tmp / rel).read_text(encoding="utf-8"),
                    f"# C\n\n## [1.0.1] - 2026-02-01\n\n### {cl.SECTIONS['Fixed'][lang]}\n- a\n\n## [1.0.0] - 2026-01-01\n",
                )
            # Without fragments and without an unreleased section there is nothing to do.
            code, _, _ = run("--dir", str(tmp / "changelog.d"), "--root", str(tmp), "assemble", "1.0.2")
            self.assertEqual(code, 1)


class RepositoryFragments(unittest.TestCase):
    def test_changelog_d_is_valid(self):
        code, _, err = run("check")
        self.assertEqual(code, 0, err)


if __name__ == "__main__":
    unittest.main()
