#!/usr/bin/env bash
# Print the CHANGELOG section for a version (defaults to client/package.json).
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

version=${1:-}
if [ -z "$version" ]; then
  version=$(node -p "require('./client/package.json').version")
fi
version=${version#v}

notes=$(awk -v header="## [$version]" '
  index($0, header) == 1 { printing = 1; print; next }
  printing && /^## \[/ { exit }
  printing { print }
' CHANGELOG.md)

if [ -z "$notes" ]; then
  echo "No CHANGELOG.md section found for $version" >&2
  exit 1
fi
printf '%s\n' "$notes"
