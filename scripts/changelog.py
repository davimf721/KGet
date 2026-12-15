#!/usr/bin/env python3
"""Changelog fragments: one file per pull request in changelog.d/.

Every PR that changes something users or contributors should know about adds
changelog.d/<name>.md (for example changelog.d/kge-75.md) instead of editing the
three CHANGELOG files, so two PRs never conflict over the same lines. When a
release is prepared, `assemble` writes the fragments into the three CHANGELOGs
as the new version's section and deletes them.

    scripts/changelog.py check                     # validate every fragment (CI runs this)
    scripts/changelog.py list                      # fragment file names (release.sh counts them)
    scripts/changelog.py preview [--version X.Y.Z] # print the section each CHANGELOG would get
    scripts/changelog.py assemble X.Y.Z [--date YYYY-MM-DD]

If a CHANGELOG still has an unreleased section ([Unreleased], [Não lançado],
[Sin publicar]), assemble keeps its entries, adds the fragments' entries after
them in each section and renames it to the version; otherwise the new section
goes above the latest version. Hidden files (.DS_Store) and editor backups
(*~, *.swp) in changelog.d/ are ignored.

A fragment has one or more sections, each with the text in the three languages:

    ## Added

    ### en
    - **Scheduled downloads:** `kget queue add <url> --at "HH:MM"` ...
      continuation lines are indented by two spaces.

    ### pt-BR
    - **Downloads agendados:** ...

    ### es
    - **Descargas programadas:** ...

Sections: Intro (a paragraph under the version heading, at most one fragment),
Added, Changed, Fixed, Removed, Security, Developer, Upgrade notes. In the
assembled CHANGELOG the sections follow that order and, inside a section, the
fragments follow their file names (natural order, so kge-9 comes before kge-75).
Standard library only; see changelog.d/README.md for the rules in prose.
"""

from __future__ import annotations

import argparse
import datetime
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FRAGMENT_DIR = ROOT / "changelog.d"
MAX_WIDTH = 120

# Output order. The headings are the ones the CHANGELOGs already use.
SECTIONS = {
    "Intro": None,
    "Added": {"en": "Added", "pt-BR": "Adicionado", "es": "Añadido"},
    "Changed": {"en": "Changed", "pt-BR": "Alterado", "es": "Cambiado"},
    "Fixed": {"en": "Fixed", "pt-BR": "Corrigido", "es": "Corregido"},
    "Removed": {"en": "Removed", "pt-BR": "Removido", "es": "Eliminado"},
    "Security": {"en": "Security", "pt-BR": "Segurança", "es": "Seguridad"},
    "Developer": {"en": "Developer", "pt-BR": "Desenvolvimento", "es": "Desarrollo"},
    "Upgrade notes": {
        "en": "Upgrade notes",
        "pt-BR": "Notas de atualização",
        "es": "Notas de actualización",
    },
}
LANGUAGES = {
    "en": Path("CHANGELOG.md"),
    "pt-BR": Path("translations/CHANGELOG.pt-BR.md"),
    "es": Path("translations/CHANGELOG.es.md"),
}
# How each CHANGELOG names the section of changes not released yet.
UNRELEASED = {"en": "Unreleased", "pt-BR": "Não lançado", "es": "Sin publicar"}
NAME_RE = re.compile(r"^[a-z0-9][a-z0-9._-]*\.md$")
EMOJI_RE = re.compile("[\U0001F000-\U0001FAFF☀-➿⬀-⯿️]")


class FragmentError(Exception):
    pass


@dataclass
class Fragment:
    path: Path
    # section -> language -> lines (without trailing blank lines)
    sections: dict[str, dict[str, list[str]]] = field(default_factory=dict)


def natural_key(name: str):
    return [int(p) if p.isdigit() else p for p in re.split(r"(\d+)", name)]


def is_ignored(name: str) -> bool:
    """README.md, hidden files (.DS_Store) and editor backups are not fragments."""
    return name == "README.md" or name.startswith(".") or name.endswith(("~", ".swp", ".swo"))


def fragment_paths(directory: Path) -> list[Path]:
    if not directory.is_dir():
        return []
    paths = [p for p in directory.iterdir() if p.is_file() and not is_ignored(p.name)]
    return sorted(paths, key=lambda p: natural_key(p.name))


def parse(path: Path) -> Fragment:
    """Reads one fragment; raises FragmentError listing every problem found."""
    errors: list[str] = []
    frag = Fragment(path)
    if not NAME_RE.match(path.name):
        errors.append("file name must be lowercase letters, digits, '.', '_' or '-' and end in .md")
    try:
        # newline="" keeps "\r\n" visible, so the CRLF check below can see it.
        with open(path, encoding="utf-8", newline="") as f:
            text = f.read()
    except UnicodeDecodeError:
        raise FragmentError(f"{path.name}: not UTF-8")
    if "\r" in text:
        errors.append("uses CRLF line endings; use LF")
    section = lang = None
    for n, line in enumerate(text.split("\n"), 1):
        where = f"line {n}"
        if line != line.rstrip():
            errors.append(f"{where}: trailing whitespace")
        if "\t" in line:
            errors.append(f"{where}: tab character")
        if EMOJI_RE.search(line):
            errors.append(f"{where}: emoji are not allowed")
        if len(line) > MAX_WIDTH:
            errors.append(f"{where}: longer than {MAX_WIDTH} characters ({len(line)})")
        if line.startswith("## "):
            section, lang = line[3:].strip(), None
            if section not in SECTIONS:
                errors.append(f"{where}: unknown section '{section}' (use: {', '.join(SECTIONS)})")
            elif section in frag.sections:
                errors.append(f"{where}: section '{section}' appears twice")
            frag.sections.setdefault(section, {})
            continue
        if line.startswith("### "):
            lang = line[4:].strip()
            if section is None:
                errors.append(f"{where}: '### {lang}' before any '## <section>'")
            elif lang not in LANGUAGES:
                errors.append(f"{where}: unknown language '{lang}' (use: {', '.join(LANGUAGES)})")
            elif lang in frag.sections[section]:
                errors.append(f"{where}: language '{lang}' appears twice in '{section}'")
            else:
                frag.sections[section][lang] = []
            continue
        if line.startswith("#"):
            errors.append(f"{where}: only '## <section>' and '### <language>' headings are allowed")
            continue
        if not line.strip():
            if section and lang in frag.sections.get(section, {}):
                frag.sections[section][lang].append("")
            continue
        if section is None or lang is None or lang not in frag.sections.get(section, {}):
            errors.append(f"{where}: text outside a '## <section>' / '### <language>' block")
            continue
        frag.sections[section][lang].append(line)

    if not frag.sections:
        errors.append("has no sections")
    for section, langs in frag.sections.items():
        for lang in LANGUAGES:
            if lang not in langs:
                errors.append(f"section '{section}' has no '### {lang}' text")
        for lang, lines in langs.items():
            while lines and not lines[-1]:
                lines.pop()
            while lines and not lines[0]:
                lines.pop(0)
            if not lines:
                errors.append(f"section '{section}', {lang}: empty")
            elif section != "Intro":
                errors.extend(
                    f"section '{section}', {lang}: {e}" for e in check_list(lines)
                )
        counts = {lang: sum(1 for l in lines if l.startswith("- ")) for lang, lines in langs.items()}
        if section != "Intro" and len(set(counts.values())) > 1:
            detail = ", ".join(f"{k} {v}" for k, v in counts.items())
            errors.append(f"section '{section}': languages have different numbers of entries ({detail})")
    if errors:
        raise FragmentError("\n".join(f"{path.name}: {e}" for e in errors))
    return frag


def check_list(lines: list[str]) -> list[str]:
    errors = []
    if not lines[0].startswith("- "):
        errors.append("must start with an entry ('- ')")
    for line in lines:
        if not line:
            errors.append("blank line inside the list")
        elif not (line.startswith("- ") or line.startswith("  ")):
            errors.append(f"'{line[:40]}': entries start with '- ', continuation lines with two spaces")
    return errors


def load(directory: Path) -> tuple[list[Fragment], list[str]]:
    fragments, errors = [], []
    for path in fragment_paths(directory):
        try:
            fragments.append(parse(path))
        except FragmentError as e:
            errors.append(str(e))
    intros = [f.path.name for f in fragments if "Intro" in f.sections]
    if len(intros) > 1:
        errors.append(f"only one fragment may have an Intro section: {', '.join(intros)}")
    return fragments, errors


def render(
    fragments: list[Fragment],
    lang: str,
    heading: str,
    existing: dict[str, list[str]] | None = None,
) -> str:
    """The section for one language, from '## [...]' to the blank line before the next one.

    `existing` holds the entries of an unreleased section already in the
    CHANGELOG (from `split_unreleased`); they come first in each section.
    """
    existing = existing or {}
    out = [heading, ""]
    for section, titles in SECTIONS.items():
        blocks = [existing[section]] if existing.get(section) else []
        blocks += [f.sections[section][lang] for f in fragments if section in f.sections]
        if not blocks:
            continue
        if titles is None:
            for block in blocks:
                out += block + [""]
            continue
        out.append(f"### {titles[lang]}")
        for block in blocks:
            out += block
        out.append("")
    return "\n".join(out) + "\n"


def unreleased_span(changelog: str) -> tuple[int, int] | None:
    """Offsets of an unreleased section ([Unreleased], [Não lançado]...), if any:
    any '## [' heading that is not a version number."""
    m = re.search(r"^## \[(?!\d).*$", changelog, re.M)
    if not m:
        return None
    nxt = re.search(r"^## \[", changelog[m.end() :], re.M)
    end = m.end() + nxt.start() if nxt else len(changelog)
    return m.start(), end


def split_unreleased(block: str, lang: str) -> dict[str, list[str]]:
    """Entries of an unreleased section by canonical section name ('Intro' for
    text before the first '###'), each without surrounding blank lines."""
    titles = {t[lang]: name for name, t in SECTIONS.items() if t}
    parts: dict[str, list[str]] = {"Intro": []}
    current = "Intro"
    for line in block.split("\n")[1:]:
        if line.startswith("### "):
            title = line[4:].strip()
            if title not in titles:
                raise FragmentError(f"unreleased section has a heading assemble does not know: '{line}'")
            current = titles[title]
            if current in parts:
                raise FragmentError(f"unreleased section has '{line}' twice")
            parts[current] = []
            continue
        parts[current].append(line)
    for lines in parts.values():
        while lines and not lines[-1]:
            lines.pop()
        while lines and not lines[0]:
            lines.pop(0)
    return parts


def assemble_text(changelog: str, fragments: list[Fragment], lang: str, heading: str, version: str) -> str:
    """The CHANGELOG with the fragments added as `heading`. An unreleased
    section already there is merged in (its entries first) and renamed;
    otherwise the new section goes before the first version."""
    if re.search(rf"^## \[{re.escape(version)}\]", changelog, re.M):
        raise FragmentError(f"already has a '## [{version}]' section")
    span = unreleased_span(changelog)
    if span:
        start, end = span
        existing = split_unreleased(changelog[start:end], lang)
        return changelog[:start] + render(fragments, lang, heading, existing) + changelog[end:]
    m = re.search(r"^## \[", changelog, re.M)
    if not m:
        raise FragmentError("has no '## [' version heading to insert before")
    return changelog[: m.start()] + render(fragments, lang, heading) + changelog[m.start() :]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dir", type=Path, default=FRAGMENT_DIR, help=argparse.SUPPRESS)
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("check", help="validate every fragment")
    sub.add_parser("list", help="print the fragment file names, one per line")
    p = sub.add_parser("preview", help="print the section each CHANGELOG would get")
    p.add_argument("--version", default="Unreleased")
    p.add_argument("--date", default=None)
    a = sub.add_parser("assemble", help="write the fragments into the CHANGELOGs and delete them")
    a.add_argument("version")
    a.add_argument("--date", default=None, help="release date, YYYY-MM-DD (default: today)")
    args = parser.parse_args(argv)

    fragments, errors = load(args.dir)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        print(f"{len(errors)} fragment problem(s); see changelog.d/README.md", file=sys.stderr)
        return 1

    if args.command == "check":
        print(f"{len(fragments)} changelog fragment(s) OK")
        return 0
    if args.command == "list":
        for frag in fragments:
            print(frag.path.name)
        return 0

    if args.command == "assemble" and not re.fullmatch(r"\d+\.\d+\.\d+", args.version):
        print(f"version must look like X.Y.Z, got '{args.version}'", file=sys.stderr)
        return 2
    date = args.date or datetime.date.today().isoformat()
    if args.date and not re.fullmatch(r"\d{4}-\d{2}-\d{2}", args.date):
        print(f"date must look like YYYY-MM-DD, got '{args.date}'", file=sys.stderr)
        return 2
    def heading(lang: str) -> str:
        if args.version == "Unreleased":
            return f"## [{UNRELEASED[lang]}]"
        return f"## [{args.version}] - {date}"

    if args.command == "preview":
        if not fragments:
            print("No changelog fragments in changelog.d/.")
            return 0
        for lang, rel in LANGUAGES.items():
            existing = None
            path = args.root / rel
            if path.exists():
                text = path.read_text(encoding="utf-8")
                span = unreleased_span(text)
                if span:
                    existing = split_unreleased(text[span[0] : span[1]], lang)
            print(f"===== {rel}")
            print(render(fragments, lang, heading(lang), existing), end="")
        return 0

    texts = {}
    for rel in LANGUAGES.values():
        with open(args.root / rel, encoding="utf-8", newline="") as f:
            texts[rel] = f.read()
    # With no fragments there is still work if an unreleased section needs
    # its version heading (a release whose entries are all in it already).
    if not fragments and not all(unreleased_span(t) for t in texts.values()):
        print("No changelog fragments in changelog.d/; nothing to assemble.", file=sys.stderr)
        return 1
    # Compute all three first, so a problem in one file changes nothing.
    updated = {}
    for lang, rel in LANGUAGES.items():
        path = args.root / rel
        try:
            updated[path] = assemble_text(texts[rel], fragments, lang, heading(lang), args.version)
        except FragmentError as e:
            print(f"{rel}: {e}", file=sys.stderr)
            return 1
    for path, text in updated.items():
        # newline="\n": no CRLF on Windows.
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
    for frag in fragments:
        frag.path.unlink()
    print(f"Wrote '{heading('en')}' into {len(updated)} CHANGELOGs from {len(fragments)} fragment(s), and deleted them.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
