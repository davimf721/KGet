#!/bin/bash
#
# Show how much disk space KGet builds use and offer to delete them.
#
# Usage: scripts/clean-space.sh [--dry-run]
#   --dry-run   list everything, ask nothing, delete nothing
#
# Nothing is deleted without an answer typed in a terminal; Enter or end of
# input means "keep". Three groups, always asked about separately:
#   1. build output of this checkout, plus target/ of the other git worktrees
#   2. release/, which may hold DMGs worth keeping
#   3. caches shared with other projects: Swift module caches, and the Docker
#      images of `cross` if Docker is already running
#
# A directory is only offered if git ignores it, it has no tracked files, it is
# not reached through a symlink, and no running build or program started from it
# is found (needs lsof; a test run between two programs can still be missed).

set -euo pipefail

usage() { sed -n '3,17p' "$0" | sed 's/^# \{0,1\}//'; }

DRY_RUN=false
for arg in "$@"; do
    case "$arg" in
        --dry-run) DRY_RUN=true ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown argument: $arg" >&2; exit 2 ;;
    esac
done

command -v git >/dev/null 2>&1 || { echo "git not found" >&2; exit 1; }
# Inherited from git aliases and hooks, these would make the checks below look at
# another repository or index.
# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars)
unset CDPATH

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
BUILD_DIRS=("target" "target 2" "macos-app/.build" "build" "fuzz/target")

ASK=true
if $DRY_RUN || [ ! -t 0 ] || [ ! -t 1 ]; then ASK=false; fi
FAILED=0

# The answer goes to $REPLY; anything but a typed line leaves it empty.
# Input typed before the question was on screen is thrown away.
ask() {
    perl -MPOSIX -e 'tcflush(0, TCIFLUSH)' 2>/dev/null || true
    printf '%s ' "$1"
    read -r REPLY || { REPLY=""; echo; }
}

confirm() {
    ask "$1 [y/N]"
    [ "$REPLY" = y ] || [ "$REPLY" = Y ]
}

kilobytes() { du -sk "$1" 2>/dev/null | cut -f1 || true; }
human() { awk -v k="$1" 'BEGIN { if (k >= 1048576) printf "%.1fG", k/1048576; else if (k >= 1024) printf "%.0fM", k/1024; else printf "%dK", k }'; }

TOP=$(git -C "$ROOT" rev-parse --show-toplevel 2>/dev/null || true)
if [ -z "$TOP" ] || [ ! "$TOP" -ef "$ROOT" ] || ! grep -qx 'name = "Kget"' "$ROOT/Cargo.toml" 2>/dev/null; then
    echo "$ROOT is not a git checkout of KGet; run scripts/clean-space.sh from one" >&2
    exit 1
fi

# Registered worktrees, one physical path per line. Deleted ones are left out.
# Paths are compared with -ef (same inode): on a case-insensitive disk the same
# directory can be spelled in more than one way.
WORKTREES=()
WORKTREE_LIST=$(git -C "$ROOT" worktree list --porcelain)
while IFS= read -r line; do
    case "$line" in "worktree "*) ;; *) continue ;; esac
    path="${line#worktree }"
    [ -d "$path" ] || continue
    path="$(cd "$path" && pwd -P)"
    WORKTREES+=("$path")
    [ ! "$path" -ef "$ROOT" ] || ROOT="$path"
done <<< "$WORKTREE_LIST"

# Is directory $2 the same as $1 or inside it?
contains() {
    local path="$2"
    while :; do
        [ ! "$path" -ef "$1" ] || return 0
        [ "$path" != / ] || return 1
        path="$(dirname "$path")"
    done
}

# Number of open executables below directory $1, ignoring case as above.
running_from() {
    lsof -d txt -Fn 2>/dev/null | PREFIX="n$1/" awk 'index(tolower($0), tolower(ENVIRON["PREFIX"])) == 1 { n++ } END { print n + 0 }' || true
}

# Why $1/$2 (checkout, relative path) must not be deleted; empty if it may be.
refusal() {
    local checkout="$1" rel="$2" dir="$1/$2" tracked other lock
    [ "$(cd "$dir" 2>/dev/null && pwd -P)" = "$dir" ] || { echo "reached through a symlink"; return; }
    tracked=$(git -C "$checkout" --literal-pathspecs ls-files -- "$rel") || { echo "git ls-files failed"; return; }
    [ -z "$tracked" ] || { echo "has files tracked by git"; return; }
    git -C "$checkout" check-ignore -q -- "$rel/" || { echo "not ignored by git"; return; }
    for other in "${WORKTREES[@]}"; do
        if contains "$dir" "$other"; then echo "contains the worktree $other"; return; fi
    done
    # cargo (.cargo*lock) and swift build (.lock) keep these open while building
    if command -v lsof >/dev/null 2>&1; then
        while IFS= read -r lock; do
            if [ -n "$(lsof -t -- "$lock" 2>/dev/null)" ]; then echo "in use by a running build"; return; fi
        done < <(find "$dir" -maxdepth 3 \( -name '.cargo*lock' -o -name .lock \) 2>/dev/null)
        [ "$(running_from "$dir")" = 0 ] || { echo "a program started from it is running"; return; }
    fi
}

# Checks again right before deleting: the listing may be minutes old.
delete_dir() {
    local why
    why=$(refusal "$1" "$2")
    if [ -n "$why" ]; then
        echo "  kept $1/$2: $why"
        FAILED=1
    elif rm -rf -- "${1:?}/${2:?}"; then
        echo "  deleted $1/$2"
    else
        echo "  could not fully delete $1/$2" >&2
        FAILED=1
    fi
}

# --- 1. Build output ---------------------------------------------------------

ITEM_CHECKOUT=()
ITEM_REL=()
TOTAL=0
add_item() {
    local dir="$1/$2" why
    if [ -L "$dir" ]; then echo "  skipped  $dir (symlink)"; return; fi
    [ -d "$dir" ] || return 0
    why=$(refusal "$1" "$2")
    if [ -n "$why" ]; then echo "  skipped  $dir ($why)"; return; fi
    ITEM_CHECKOUT+=("$1")
    ITEM_REL+=("$2")
    TOTAL=$((TOTAL + $(kilobytes "$dir")))
    printf '  %7s  %s\n' "$(du -sh "$dir" 2>/dev/null | cut -f1 | tr -d ' ')" "$dir"
}

echo "Build output (cargo and swift recreate it):"
for rel in "${BUILD_DIRS[@]}"; do add_item "$ROOT" "$rel"; done
for worktree in "${WORKTREES[@]}"; do
    [ "$worktree" -ef "$ROOT" ] || add_item "$worktree" target
done
COUNT=${#ITEM_REL[@]}
printf '  %7s  total, %d item(s)\n' "$(human "$TOTAL")" "$COUNT"
[ -z "${CARGO_TARGET_DIR:-}" ] || echo "  note: CARGO_TARGET_DIR=$CARGO_TARGET_DIR is not checked or deleted"

if $ASK && [ "$COUNT" -gt 0 ]; then
    if [ "${#WORKTREES[@]}" -gt 1 ]; then
        echo "  'all' includes the other worktrees listed above; someone may be working in them."
    fi
    ask "Type 'all' to delete these, 'each' to choose one by one, Enter to keep them:"
    MODE="$REPLY"
    if [ "$MODE" = all ] || [ "$MODE" = each ]; then
        for ((i = 0; i < COUNT; i++)); do
            if [ "$MODE" = all ] || confirm "Delete ${ITEM_CHECKOUT[$i]}/${ITEM_REL[$i]}?"; then
                delete_dir "${ITEM_CHECKOUT[$i]}" "${ITEM_REL[$i]}"
            fi
        done
    else
        echo "  kept"
    fi
fi

# --- 2. release/ ------------------------------------------------------------

if [ -d "$ROOT/release" ] || [ -L "$ROOT/release" ]; then
    echo
    echo "Local release files (may include DMGs you want to keep):"
    if [ -L "$ROOT/release" ]; then WHY="symlink"; else WHY=$(refusal "$ROOT" release); fi
    if [ -n "$WHY" ]; then
        echo "  skipped  $ROOT/release ($WHY)"
    else
        printf '  %7s  %s\n' "$(du -sh "$ROOT/release" 2>/dev/null | cut -f1 | tr -d ' ')" "$ROOT/release"
        ls -lhA "$ROOT/release" | sed 's/^/    /'
        if $ASK; then
            ask "Type 'release' to delete all of it, Enter to keep it:"
            if [ "$REPLY" = release ]; then delete_dir "$ROOT" release; else echo "  kept"; fi
        fi
    fi
fi

# --- 3. Shared caches -------------------------------------------------------

echo
echo "Shared with other projects (each one asked separately):"
SHARED=0

# Default of build-native-macos.sh, and the compiler's own cache.
SWIFT_CACHES=("/private/tmp/kget-swift-module-cache")
if [ "$(uname -s)" = Darwin ]; then
    USER_CACHE=$(getconf DARWIN_USER_CACHE_DIR 2>/dev/null || true)
    [ -z "$USER_CACHE" ] || SWIFT_CACHES+=("${USER_CACHE%/}/clang/ModuleCache")
fi
for cache in "${SWIFT_CACHES[@]}"; do
    [ -d "$cache" ] && [ ! -L "$cache" ] || continue
    SHARED=1
    printf '  %7s  %s (Swift modules)\n' "$(du -sh "$cache" 2>/dev/null | cut -f1 | tr -d ' ')" "$cache"
    if $ASK && confirm "Delete this cache? Other Swift projects will rebuild it."; then
        if rm -rf -- "${cache:?}"; then echo "  deleted $cache"; else FAILED=1; fi
    fi
done

# `docker info` only talks to a running daemon; it does not start one.
if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    IMAGES=$(docker image ls --filter 'reference=ghcr.io/cross-rs/*' --format '{{.Repository}}:{{.Tag}} {{.ID}} {{.Size}}') || IMAGES=""
    # Read on fd 3 so the questions can still read the terminal.
    while read -r image id size <&3; do
        case "$image" in ghcr.io/cross-rs/*) ;; *) continue ;; esac
        SHARED=1
        printf '  %7s  %s (Docker image)\n' "$size" "$image"
        # An untagged image can only be removed by ID.
        case "$image" in *":<none>") target="$id" ;; *) target="$image" ;; esac
        if $ASK && confirm "Delete this image?"; then
            docker image rm "$target" >/dev/null || FAILED=1
        fi
    done 3<<< "$IMAGES"
else
    echo "  Docker is not running; its images were not checked"
fi
[ "$SHARED" = 1 ] || echo "  nothing found"

if $DRY_RUN; then
    echo
    echo "Dry run: nothing was deleted."
elif ! $ASK; then
    echo
    echo "Input or output is not a terminal: nothing was deleted."
fi
exit "$FAILED"
