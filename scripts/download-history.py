#!/usr/bin/env python3
"""Download figures of the README: updates docs/downloads/.

    python3 scripts/download-history.py

.github/workflows/download-history.yml runs it every week and commits the result to main. It needs the
GitHub CLI (`gh`), signed in, and the network. Writes:

    crates-io.csv         downloads per month on crates.io, of KGet and of KelpsGet, its name until May 2025
    github-releases.csv   downloads per release on GitHub, now
    history-light.svg, history-dark.svg   the picture in the three READMEs

crates.io's API has the last 90 days, so it has to run at least every two months: it counts again the last month of
crates-io.csv, adds the new ones, and stops if days are missing. The older months came from the daily files in
https://static.crates.io/archive/version-downloads/ (on 2026-12-31 they added up to within 1% of the totals of
the API; 1 to 5 October 2026 were in neither). GitHub has no history, only one running total per file.

A GitHub download here is a download of a program. Left out: the checksums and the package manifests, and,
from 1.9.1 on, the files that the CI downloads to test `kget update` (see ci_downloads). GitHub cannot tell
those downloads from the ones people make. Standard library only.
"""

import csv
import datetime
import json
import re
import subprocess
import urllib.request
from pathlib import Path

REPO = "davimf721/KGet"
CRATES = {"KelpsGet": "kelpsget", "KGet": "Kget"}  # in the order of the CSV and of the chart
OUT = Path(__file__).resolve().parent.parent / "docs" / "downloads"
FONT = "-apple-system,BlinkMacSystemFont,'Segoe UI','Noto Sans',Helvetica,Arial,sans-serif"
THEMES = {
    "light": {
        "ink": "#191919", "soft": "#59636e", "grid": "#d8dee4",
        "KelpsGet": "#f47230", "KGet": "#257de0", "GitHub": "#00b894",
    },
    "dark": {
        "ink": "#efefef", "soft": "#9198a1", "grid": "#30363d",
        "KelpsGet": "#e76624", "KGet": "#338ced", "GitHub": "#00a888",
    },
}


def crates_io(path):
    request = urllib.request.Request(f"https://crates.io/api/v1/crates/{path}", headers={"User-Agent": "kget-readme"})
    with urllib.request.urlopen(request, timeout=60) as r:
        return json.load(r)


def update_months(today):
    """The months of crates-io.csv, with the ones the API still has counted again."""
    file = OUT / "crates-io.csv"
    with file.open(newline="") as f:
        months = {row["month"]: {name: int(row[name]) for name in CRATES} for row in csv.DictReader(f)}
    month = datetime.date.fromisoformat(f"{max(months)}-01")
    if month < today - datetime.timedelta(days=85):  # the API has 90 days; a few less, to be safe
        raise SystemExit(f"error: crates.io no longer has all of {max(months)}: take it from the archive")
    recent = {}
    while month <= today:
        recent[f"{month:%Y-%m}"] = dict.fromkeys(CRATES, 0)
        month = (month + datetime.timedelta(days=32)).replace(day=1)
    for name, crate in CRATES.items():
        answer = crates_io(f"{crate}/downloads")
        for day in answer["version_downloads"] + answer["meta"]["extra_downloads"]:
            if day["date"][:7] in recent:
                recent[day["date"][:7]][name] += day["downloads"]
    months.update(recent)
    write_csv(file, ["month", *CRATES], ([m, *months[m].values()] for m in sorted(months)))
    return months


def ci_downloads(version):
    """The files of a release that .github/workflows/ci.yml downloads, itself or through `kget update`."""
    if version == "beta" or tuple(map(int, version.split("."))) < (1, 9, 1):
        return set()
    return {
        f"kget-{version}-windows-x64.exe", f"kget-{version}-windows-x64-gui.exe", f"KGet-{version}-windows-x64.msi",
        f"kget-{version}-linux-x64", f"kget-{version}-linux-x64-gui", f"KGet-{version}-x86_64.AppImage",
        f"kget_{version}_amd64.deb",
    }  # fmt: skip


def update_releases():
    """[version, date, downloads of programs, every download GitHub counted], oldest first."""
    command = ["gh", "api", f"repos/{REPO}/releases?per_page=100"]
    releases = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)
    if len(releases) == 100:
        raise SystemExit("error: more than one page of releases; read the next ones too")
    rows = []
    for release in releases:
        if release["draft"]:
            continue
        version = release["tag_name"].removeprefix("v")
        left_out = ci_downloads(version)
        files = {a["name"]: a["download_count"] for a in release["assets"]}
        programs = sum(
            n for name, n in files.items()
            if name not in left_out and not re.search("SHA256SUMS|package-manifests", name)
        )  # fmt: skip
        rows.append([version, release["published_at"][:10], programs, sum(files.values())])
    rows.sort(key=lambda row: row[1])
    write_csv(OUT / "github-releases.csv", ["release", "published", "downloads", "counted_by_github"], rows)
    return rows


def write_csv(file, header, rows):
    with file.open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows([header, *rows])


def draw(theme, today, crates_totals, months, releases):
    c = THEMES[theme]
    svg = []

    def text(x, y, words, size=15, color="ink", anchor="start", more=""):
        svg.append(
            f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{c[color]}" text-anchor="{anchor}"{more}>'
            f"{words}</text>"
        )

    bold = ' font-weight="600"'
    github_total = sum(row[2] for row in releases)
    everything = sum(crates_totals.values()) + github_total
    for x, number, label, color in (
        (20, everything, f"downloads by {today}", None),
        (300, crates_totals["KGet"], "KGet, crates.io", "KGet"),
        (490, crates_totals["KelpsGet"], "KelpsGet, crates.io", "KelpsGet"),
        (710, github_total, "GitHub releases", "GitHub"),
    ):
        text(x, 48, f"{number:,}", 42 if color is None else 32, more=bold)
        if color:
            svg.append(f'<rect x="{x}" y="62" width="13" height="13" rx="3" fill="{c[color]}"/>')
        text(x + 20 if color else x, 74, label, 16, "soft")

    # crates.io: running total at the end of each month. One panel per name, on the same scale.
    names = sorted(months)
    top, bottom, width = 160, 330, 370
    top_value = (max(sum(m[name] for m in months.values()) for name in CRATES) // 1000 + 1) * 1000
    step = 1000 * (top_value // 5000 + 1)
    scale = (bottom - top) / top_value
    for left, name, title in (
        (64, "KGet", "KGet on crates.io, running total"),
        (510, "KelpsGet", "KelpsGet (old name), running total"),
    ):
        text(left - 44, 128, title, 18, more=bold)
        for value in range(0, top_value + 1, step):
            y = bottom - value * scale
            svg.append(f'<path d="M{left} {y:.1f}h{width}" stroke="{c["grid"]}"/>')
            text(left - 8, y + 5, f"{value:,}", 14, "soft", "end")
        total, points = 0, [f"{left} {bottom}"]
        for i, month in enumerate(names):
            total += months[month][name]
            points.append(f"{left + width * (i + 1) / len(names):.1f} {bottom - total * scale:.1f}")
        line = "L".join(points)
        svg.append(f'<path d="M{line}V{bottom}Z" fill="{c[name]}" fill-opacity=".2"/>')
        svg.append(f'<path d="M{line}" fill="none" stroke="{c[name]}" stroke-width="2.5" stroke-linejoin="round"/>')
        for i in range(0, len(names), len(names) // 5 + 1):
            month = datetime.date.fromisoformat(f"{names[i]}-01")
            text(left + width * i / len(names), bottom + 22, f"{month:%b %Y}", 14, "soft", "middle")

    # GitHub: one bar per release.
    top, bottom, right = 430, 580, 880
    text(20, 396, "GitHub, downloads of each release", 18, more=bold)
    slot = (right - 20) / len(releases)
    scale = (bottom - top) / max(row[2] for row in releases)
    for i, (version, _, programs, _) in enumerate(releases):
        x, height = 20 + slot * i, max(programs * scale, 1)
        width, r = min(slot - 6, 40), min(4, height)
        svg.append(
            f'<path d="M{x:.1f} {bottom}v{r - height:.1f}q0 {-r:.1f} {r:.1f} {-r:.1f}h{width - 2 * r:.1f}'
            f'q{r:.1f} 0 {r:.1f} {r:.1f}v{height - r:.1f}z" fill="{c["GitHub"]}"/>'
        )
        middle = x + width / 2
        text(middle, bottom - height - 7, programs, 14, "ink", "middle")
        turn = f' transform="rotate(-45 {middle + 5:.1f} {bottom + 18})"'
        text(middle + 5, bottom + 18, version, 14, "soft", "end", turn)
    svg.append(f'<path d="M20 {bottom}H{right}" stroke="{c["grid"]}"/>')
    body = "\n".join(svg)
    (OUT / f"history-{theme}.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 900 640" width="900" height="640" '
        f'font-family="{FONT}">\n{body}\n</svg>\n'
    )


def main():
    today = datetime.datetime.now(datetime.timezone.utc).date()
    months = update_months(today)
    releases = update_releases()
    crates_totals = {name: crates_io(crate)["crate"]["downloads"] for name, crate in CRATES.items()}
    for theme in THEMES:
        draw(theme, today, crates_totals, months, releases)
    print(f"crates.io {crates_totals}, GitHub {sum(r[2] for r in releases)} of {sum(r[3] for r in releases)} counted")


if __name__ == "__main__":
    main()
