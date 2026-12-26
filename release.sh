#!/usr/bin/env bash
#
# KGet release helper
# ===================
# Releases are built and published by GitHub Actions (.github/workflows/release.yml).
# This script compiles nothing: it checks that origin/main is ready and starts
# that workflow. The workflow creates the tag once every build has passed, so
# do not create or push the tag by hand.
#
# Usage:
#   ./release.sh                 # validate, ask for confirmation, start the Release workflow
#   ./release.sh --dry-run       # validate only; changes nothing, locally or on GitHub
#   ./release.sh --local-build   # build the macOS CLI and DMG on this Mac; publishes nothing
#   ./release.sh --rehearse      # run the whole Release workflow on the current branch with
#                                # dry_run: builds and checks every file, publishes nothing,
#                                # creates no tag (the branch must be pushed)
#   ./release.sh --help
#
# Requires: git, curl, python3 and an authenticated gh. --local-build needs macOS, cargo and Xcode.

set -euo pipefail

REPO="davimf721/KGet"
BRANCH="main"
WORKFLOW="release.yml"
REMOTE="${KGET_RELEASE_REMOTE:-origin}"

info() { echo "==> $*"; }
ok()   { echo "ok:      $*"; }
warn() { echo "warning: $*"; }
die()  { echo "error: $*" >&2; exit 1; }

# Validation problems are collected so one run shows all of them.
PROBLEMS=0
problem() { echo "FAILED:  $*" >&2; PROBLEMS=$((PROBLEMS + 1)); }

usage() { sed -n '/^# Usage:/,/^# Requires/p' "$0" | sed 's/^# \{0,1\}//'; }

DRY_RUN=false
LOCAL_BUILD=false
REHEARSE=false
for arg in "$@"; do
    case "$arg" in
        --dry-run)     DRY_RUN=true ;;
        --local-build) LOCAL_BUILD=true ;;
        --rehearse)    REHEARSE=true ;;
        --help|-h)     usage; exit 0 ;;
        *)             die "Unknown argument: $arg. Use --help." ;;
    esac
done

cd "$(dirname "$0")"

# First `version = "..."` of a Cargo.toml (the [package] one).
cargo_version() { sed -n 's/^version = "\(.*\)"/\1/p' "$1" | head -n 1; }

# Version of package $1 in Cargo.lock.
lock_version() {
    awk -v name="name = \"$1\"" '
        $0 == name { found = 1; next }
        found { gsub(/^version = "|"$/, ""); print; exit }
    ' Cargo.lock
}

# Value of the <string> that follows <key>$2</key> in plist $1.
plist_value() {
    awk -v key="<key>$2</key>" '
        index($0, key) { found = 1; next }
        found { gsub(/^[[:space:]]*<string>|<\/string>.*$/, ""); print; exit }
    ' "$1"
}

json_version() { sed -n 's/^  "version": "\(.*\)",\{0,1\}$/\1/p' "$1" | head -n 1; }

VERSION=$(cargo_version Cargo.toml)
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Cargo.toml version '$VERSION' is not X.Y.Z"
TAG="v${VERSION}"

local_build() {
    local cli="release/kget-${VERSION}-macos-arm64"
    if $DRY_RUN; then
        echo "DRY RUN: would compile the Rust CLI and the app, writing $cli and release/KGet-${VERSION}-macOS-Native.dmg"
        return
    fi
    [ "$(uname -s)" = Darwin ] || die "--local-build only works on macOS"
    info "Local build of KGet ${VERSION}; nothing will be published"
    ./build-native-macos.sh
    cp target/release/kget "$cli"
    ok "Local artifacts are in release/"
}

check_version() { # file, found version
    if [ "$2" = "$VERSION" ]; then
        ok "$1 is at ${VERSION}"
    else
        problem "$1 is at '${2}', expected ${VERSION}"
    fi
}

# Entries wait in changelog.d/ until the version-bump PR runs
# `scripts/changelog.py assemble X.Y.Z`; a fragment left there would be missing
# from the release notes. --dry-run also shows what assemble would write.
check_changelog_fragments() {
    local out pending
    if ! command -v python3 > /dev/null; then
        problem "python3 is needed to check changelog.d/"
        return
    fi
    if ! out=$(python3 scripts/changelog.py check 2>&1); then
        problem "changelog.d/ has malformed fragments:"
        echo "$out" | sed 's/^/         /' >&2
        return
    fi
    # The script decides what counts (README.md, .DS_Store and backups do not).
    pending=$(python3 scripts/changelog.py list | wc -l | tr -d ' ')
    if [ "$pending" = 0 ]; then
        ok "No changelog fragments waiting in changelog.d/"
        return
    fi
    problem "$pending changelog fragment(s) in changelog.d/ are not in the CHANGELOGs; run 'scripts/changelog.py assemble ${VERSION}' in the version-bump PR"
    if $DRY_RUN; then
        info "Preview: what 'scripts/changelog.py assemble ${VERSION}' would write"
        python3 scripts/changelog.py preview --version "$VERSION" | sed 's/^/    /'
    fi
}

# SECURITY.md promises fixes for the newest minor version only, so the row of
# the one about to ship has to say so: "| 1.9.x | Yes |".
check_supported_version() {
    local minor="${VERSION%.*}.x"
    if awk -F'|' -v minor="$minor" '
        { gsub(/[[:space:]]/, "") }
        $2 == minor && $3 == "Yes" { found = 1 }
        END { exit !found }
    ' SECURITY.md; then
        ok "SECURITY.md lists ${minor} as supported"
    else
        problem "SECURITY.md does not list ${minor} as supported; update its table in the version-bump PR"
    fi
}

check_version_files() {
    local plist key file stale
    check_version crates/kget-ffi/Cargo.toml "$(cargo_version crates/kget-ffi/Cargo.toml)"
    check_version "Cargo.lock (Kget)" "$(lock_version Kget)"
    check_version "Cargo.lock (kget-ffi)" "$(lock_version kget-ffi)"
    check_version browser-extension/manifest.json "$(json_version browser-extension/manifest.json)"
    for plist in macos-app/KGet/Info.plist macos-app/ShareExtension/Info.plist; do
        for key in CFBundleShortVersionString CFBundleVersion; do
            check_version "$plist ($key)" "$(plist_value "$plist" "$key")"
        done
    done

    # The workflow takes the release notes from this section.
    if awk -v heading="## [${VERSION}]" '
        index($0, heading) == 1 { on = 1; next }
        on && /^## \[/ { exit }
        on && NF { found = 1; exit }
        END { exit !found }
    ' CHANGELOG.md; then
        ok "CHANGELOG.md has notes for ${VERSION}"
    else
        problem "CHANGELOG.md has no notes under '## [${VERSION}]'"
    fi
    check_changelog_fragments
    check_supported_version

    # Visible version in the docs: worth fixing, but it does not break a release.
    for file in README.md translations/README.*.md; do
        grep -qxF "# KGet v${VERSION}" "$file" || warn "$file does not have the title '# KGet v${VERSION}'"
    done
    for file in README.md LIB.md translations/README.*.md translations/LIB.*.md; do
        stale=$(grep -E '^Kget = .*"[0-9]+\.[0-9.]+"' "$file" | grep -vF "\"${VERSION}\"" || true)
        [ -z "$stale" ] || warn "$file has a Kget dependency example that is not at ${VERSION}"
    done
}

check_git() {
    local changes refs remote_head
    if ! changes=$(git status --porcelain --untracked-files=no); then
        problem "git status failed"
    elif [ -n "$changes" ]; then
        problem "The working tree has uncommitted changes"
    else
        ok "No uncommitted changes"
    fi
    # The workflow builds what is on GitHub, so untracked files cannot leak into
    # a release; they are only shown in case one was meant to be committed.
    if [ -n "$(git ls-files --others --exclude-standard)" ]; then
        warn "There are untracked files; they will not be part of the release"
    fi

    # ls-remote instead of fetch: nothing is written to the local repository.
    if ! refs=$(git ls-remote "$REMOTE" "refs/heads/${BRANCH}" "refs/tags/${TAG}"); then
        problem "Could not read ${REMOTE}"
        return
    fi
    remote_head=$(awk -v ref="refs/heads/${BRANCH}" '$2 == ref { print $1 }' <<< "$refs")
    if [ "$HEAD_SHA" = "$remote_head" ]; then
        ok "HEAD is ${REMOTE}/${BRANCH} (${HEAD_SHA})"
    else
        problem "HEAD (${HEAD_SHA}) is not ${REMOTE}/${BRANCH} (${remote_head:-not found}); merge and pull first"
    fi
    if grep -qF "refs/tags/${TAG}" <<< "$refs"; then
        problem "Tag ${TAG} already exists on ${REMOTE}"
    elif git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null; then
        problem "Tag ${TAG} exists locally; the workflow creates it, so delete it with: git tag -d ${TAG}"
    else
        ok "Tag ${TAG} does not exist yet"
    fi
}

check_github() {
    local ci running releases
    if ! gh auth status >/dev/null 2>&1; then
        problem "gh is not authenticated (run: gh auth login)"
        return
    fi

    # Latest CI run of this exact commit on main.
    if ! ci=$(gh run list -R "$REPO" --workflow ci.yml --branch "$BRANCH" --commit "$HEAD_SHA" \
        --limit 1 --json status,conclusion --jq '.[] | .status + "/" + .conclusion'); then
        problem "Could not read the CI runs"
    elif [ "$ci" = "completed/success" ]; then
        ok "CI passed on ${HEAD_SHA}"
    else
        problem "CI is not green on ${HEAD_SHA}: ${ci:-no run found}"
    fi

    if ! running=$(gh run list -R "$REPO" --workflow "$WORKFLOW" --limit 20 --json status \
        --jq '[.[] | select(.status != "completed")] | length'); then
        problem "Could not read the Release runs"
    elif [ "$running" = 0 ]; then
        ok "No Release run in progress"
    else
        problem "A Release run is already in progress"
    fi

    # Includes drafts, which have no tag yet.
    if ! releases=$(gh release list -R "$REPO" --limit 1000 --json tagName --jq '.[].tagName'); then
        problem "Could not read the GitHub releases"
    elif grep -qxF "$TAG" <<< "$releases"; then
        problem "GitHub release ${TAG} already exists (maybe as a draft)"
    else
        ok "GitHub release ${TAG} does not exist yet"
    fi
}

# Reminder only: every merged pull request from someone else should be linked
# in CONTRIBUTORS.md.
check_credits() {
    local prs number login missing=0
    if ! prs=$(gh pr list -R "$REPO" --state merged --limit 1000 --json number,author \
        --jq '.[] | select((.author.is_bot | not) and .author.login != "'"${REPO%%/*}"'") | "\(.number) \(.author.login)"'); then
        warn "Could not read the merged pull requests to check CONTRIBUTORS.md"
        return
    fi
    while read -r number login; do
        [ -n "$number" ] || continue
        grep -qF "/pull/${number})" CONTRIBUTORS.md && continue
        warn "PR #${number} by ${login} is not credited in CONTRIBUTORS.md"
        missing=1
    done <<< "$prs"
    [ "$missing" = 1 ] || ok "CONTRIBUTORS.md credits every merged outside pull request"
}

check_crates_io() {
    local status
    # Anything but a clear "not found" counts as a failure.
    status=$(curl -sS -o /dev/null -w '%{http_code}' -A "release-check/1.0" \
        "https://crates.io/api/v1/crates/Kget/${VERSION}") || true
    case "$status" in
        404) ok "Kget ${VERSION} is not on crates.io yet" ;;
        200) problem "Kget ${VERSION} is already on crates.io" ;;
        *)   problem "Could not check crates.io (HTTP ${status:-none})" ;;
    esac
}

if $LOCAL_BUILD; then
    local_build
    exit 0
fi

# Rehearsal: the Release workflow with dry_run on the current branch, as it is
# on GitHub. It passes no tag; the workflow then publishes nothing (see the
# dry_run guards in release.yml) and keeps the files as the run's artifacts.
if $REHEARSE; then
    command -v gh >/dev/null 2>&1 || die "gh not found"
    REF=$(git rev-parse --abbrev-ref HEAD)
    [ "$REF" != HEAD ] || die "Detached HEAD: check out the branch to rehearse"
    git fetch --quiet "$REMOTE" "$REF" 2>/dev/null || die "Branch $REF is not on $REMOTE; push it first"
    [ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] ||
        die "$REF differs from $REMOTE/$REF; push (or pull) first so the rehearsal runs what you have"
    REHEARSAL=(gh workflow run "$WORKFLOW" -R "$REPO" --ref "$REF" -f dry_run=true)
    if $DRY_RUN; then
        echo "DRY RUN: would run: ${REHEARSAL[*]}"
        exit 0
    fi
    "${REHEARSAL[@]}"
    ok "Rehearsal of $REF started (nothing is published): https://github.com/${REPO}/actions/workflows/${WORKFLOW}"
    exit 0
fi

command -v git >/dev/null 2>&1 || die "git not found"
command -v gh >/dev/null 2>&1 || die "gh not found"
command -v curl >/dev/null 2>&1 || die "curl not found"
HEAD_SHA=$(git rev-parse HEAD)

info "Checking KGet ${VERSION}"
check_version_files
check_git
check_github
check_credits
check_crates_io
[ "$PROBLEMS" -eq 0 ] || die "${PROBLEMS} check(s) failed; nothing was started"

# `commit` makes the workflow stop if main moved after these checks.
DISPATCH=(gh workflow run "$WORKFLOW" -R "$REPO" --ref "$BRANCH" -f "tag=${TAG}" -f "commit=${HEAD_SHA}")

if $DRY_RUN; then
    echo "DRY RUN: would run: ${DISPATCH[*]}"
    exit 0
fi

echo
echo "This publishes KGet ${VERSION} from ${HEAD_SHA}: GitHub release, crates.io, Homebrew tap and Scoop bucket."
echo "A version published to crates.io cannot be replaced."
printf "Type '%s' to start the Release workflow: " "$VERSION"
read -r answer || answer=""
[ "$answer" = "$VERSION" ] || die "Aborted; nothing was started"

"${DISPATCH[@]}"
ok "Release workflow started: https://github.com/${REPO}/actions/workflows/${WORKFLOW}"
