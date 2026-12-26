#!/usr/bin/env bash
# The official winget and Scoop schemas in packaging/schemas/, copied from the
# commits below so CI does not need GitHub's raw file server to be up.
#
#   scripts/package-schemas.sh check     the copy matches SHA256SUMS (no network)
#   scripts/package-schemas.sh compare   the copy is what the pinned commits have
#   scripts/package-schemas.sh update    downloads the copy again, writes SHA256SUMS
#
# To move to newer schemas, change the commits (and the winget version, also in
# check-package-manifests.py and packaging/winget/), then run update.
#
# compare fails if a file differs or is not at its address (404), but only warns
# if the server cannot be reached or answers with a temporary error.
set -euo pipefail

WINGET_COMMIT=dafe5e7795c6b36e2a8cea86aa9fddec898df795
WINGET_VERSION=1.28.0
SCOOP_COMMIT=79669717fe3e53ba642ec073a45bbe53acb77b8e
# Only the tests change this.
RAW="${KGET_SCHEMAS_SERVER:-https://raw.githubusercontent.com}"

DIR="$(cd "$(dirname "$0")/.." && pwd)/packaging/schemas"
FILES=(
  "manifest.defaultLocale.$WINGET_VERSION.json"
  "manifest.installer.$WINGET_VERSION.json"
  "manifest.version.$WINGET_VERSION.json"
  scoop.schema.json
)

sha256() {
  if command -v sha256sum > /dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

url() {
  case "$1" in
    scoop.schema.json) echo "$RAW/ScoopInstaller/Scoop/$SCOOP_COMMIT/schema.json" ;;
    *) echo "$RAW/microsoft/winget-cli/$WINGET_COMMIT/schemas/JSON/manifests/v$WINGET_VERSION/$1" ;;
  esac
}

# Downloads every schema into $1. Returns 2 for a temporary problem (network,
# 408, 429, 5xx, a cut download) that outlasted the retries, 1 for anything else.
download() {
  local file code status
  for file in "${FILES[@]}"; do
    status=0
    # curl waits 1, 2, 4, 8 and 16 s between the attempts.
    code=$(curl -sSL --fail --retry 5 --retry-connrefused --retry-max-time 60 \
      --connect-timeout 10 --max-time 30 -w '%{http_code}' -o "$1/$file" "$(url "$file")") || status=$?
    # With --retry, some versions of curl exit with 0 on a 404 and on a download
    # that was cut short, so the code and the JSON are checked too.
    if [ "$status" -eq 0 ] && [ "$code" = 200 ]; then
      python3 -m json.tool "$1/$file" > /dev/null && continue
      echo "$file: the download is not complete JSON" >&2
      return 2
    fi
    echo "$file: curl exit $status, HTTP $code" >&2
    case "$code" in
      000 | 2?? | 408 | 429 | 5??) return 2 ;;
      *) return 1 ;;
    esac
  done
}

check() {
  local expected actual
  expected=$(printf '%s\n' "${FILES[@]}" | LC_ALL=C sort)
  actual=$(awk '{print $2}' "$DIR/SHA256SUMS" | LC_ALL=C sort)
  if [ "$expected" != "$actual" ]; then
    echo "error: packaging/schemas/SHA256SUMS does not list exactly the schemas of this script" >&2
    return 1
  fi
  (cd "$DIR" && sha256 -c SHA256SUMS)
}

case "${1:-}" in
  check) check ;;
  compare)
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    status=0
    download "$tmp" || status=$?
    if [ "$status" -eq 2 ]; then
      echo "::warning::the schema server is not available; packaging/schemas was not compared with its source"
      exit 0
    fi
    [ "$status" -eq 0 ] || exit 1
    for file in "${FILES[@]}"; do
      if ! cmp "$tmp/$file" "$DIR/$file"; then
        echo "error: packaging/schemas/$file is not the file of the pinned commit; run scripts/package-schemas.sh update" >&2
        status=1
      fi
    done
    [ "$status" -eq 0 ] || exit 1
    echo "packaging/schemas matches the pinned commits"
    ;;
  update)
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    download "$tmp"
    rm -f "$DIR"/*.json
    for file in "${FILES[@]}"; do cp "$tmp/$file" "$DIR/$file"; done
    (cd "$DIR" && sha256 "${FILES[@]}" > SHA256SUMS)
    check
    ;;
  *)
    echo "usage: $0 check|compare|update" >&2
    exit 2
    ;;
esac
