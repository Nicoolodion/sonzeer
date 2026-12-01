#!/usr/bin/env sh
# Bump or verify the client version across package.json, tauri.conf.json and
# both Cargo manifests. Usage: scripts/version.sh [--check|0.2.0]
set -eu
cd "$(dirname "$0")/../client"
if [ "${1:-}" = "--check" ]; then
  exec node scripts/sync-version.mjs --check
elif [ -n "${1:-}" ]; then
  node -e '
    const fs = require("fs");
    const pkg = JSON.parse(fs.readFileSync("package.json", "utf8"));
    pkg.version = process.argv[1];
    fs.writeFileSync("package.json", JSON.stringify(pkg, null, 2) + "\n");
  ' "$1"
  exec node scripts/sync-version.mjs
else
  exec node scripts/sync-version.mjs
fi
